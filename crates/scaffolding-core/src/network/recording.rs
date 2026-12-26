//! Packet recordings: record the PLAY packets of a connection in a file, read them again, and show
//! a recording to another player.
//!
//! A recording has the packets in both directions with the time of each packet. The connection
//! task records the packets, so the game loop does no work for it. A writer thread compresses the
//! packets and writes the file. The module is behind the `recording` crate feature.
//!
//! Start a recording with `Player::start_recording` (or `ConnectionHandle::start_recording`), or
//! let the server record automatically with `[recording] mode` in the config:
//! - `world`: each player, from the join to the quit (one file for each session).
//! - `players`: only the players in `[recording] players`, from the join to the quit.
//! - `chunks`: only the players in the chunk areas of `[recording] chunks`, from the time that
//!   they go into an area to the time that they leave all areas. The file gets only the chunks
//!   and the block changes of the areas. When a recording starts, the player gets the chunks and
//!   the entities of its view again, so that the recording has them.
//!
//! Plugins change the automatic recordings at run time with `GameContext::recording`
//! (`AutoRecording`).
//!
//! Uses:
//! - Debugging: read a recording with `Recording::read` and print the packets.
//! - Repeatable tests: a headless client logs in and sends the serverbound packets of a recording
//!   again, then compares the clientbound packets (see the `replay_client` testbed).
//! - In-game replays: `ReplayView` changes the clientbound packets of a recording so that another
//!   player can watch them (see the `replays` example).
//!
//! # File format
//!
//! The file is one gzip stream. It starts with a header: the magic bytes `SCREC`, the format
//! version (one byte), the protocol version (`i32`), the player name (a `u16` length and UTF-8
//! bytes), the player UUID (16 bytes) and the start time (milliseconds since the Unix epoch,
//! `u64`). All numbers are little-endian. Each record follows: the time since the start in
//! microseconds (`u64`), the direction (one byte: 0 clientbound, 1 serverbound), the length of the
//! packet (`u32`), and the packet (the packet ID and the data, with no length prefix and no
//! compression).

use crate::entity::EntityType;
use crate::instance::InstanceId;
use crate::instance::chunk::ChunkPos;
use crate::network::Frame;
use crate::player::Vec3;
use flate2::Compression;
use flate2::read::{GzDecoder, ZlibDecoder};
use flate2::write::GzEncoder;
use log::{error, warn};
use sandstone::network::network_error::NetworkError;
use sandstone::protocol::game::player::player_action::{AddPlayerData, EnumSet, PlayerAction, PlayerInfoEntry, PlayerInfoUpdateData};
use sandstone::protocol::packets::packet_definer::{PacketDirection, PacketState};
use sandstone::protocol::packets::packet_parts::entity::PositionPath;
use sandstone::protocol::packets::packet_parts::player::TeleportFlags;
use sandstone::protocol::packets::{
	EntityAnimationPacket, EntityPositionSyncPacket, Packet, PlayerInfoRemovePacket, PlayerInfoUpdatePacket, RemoveEntitiesPacket, SetHeadRotationPacket, SpawnEntityPacket, UnloadChunkPacket,
};
use sandstone::protocol::serialization::serializer_types::{PrefixedArray, PrefixedOptional};
use sandstone::protocol::serialization::{McDeserialize, McDeserializer, McSerialize, McSerializer, StateBasedDeserializer};
use sandstone::protocol_types::datatypes::internal_types::{Angle, LpVec3, TripleDouble};
use sandstone::protocol_types::datatypes::var_types::VarInt;
use sandstone::protocol_types::protocol_verison::ProtocolVerison;
use std::collections::HashSet;
use std::fmt::{Display, Formatter};
use std::fs::File;
use std::io::{BufReader, BufWriter, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const MAGIC: &[u8; 5] = b"SCREC";
/// The version of the file format.
pub const FORMAT_VERSION: u8 = 1;
/// The file extension of recordings.
pub const EXTENSION: &str = "screc";
/// The largest packet that a recording can have (the vanilla limit of an uncompressed packet).
const MAX_RECORD_LEN: usize = 8 * 1024 * 1024;

/// The direction of a recorded packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
	/// From the server to the client.
	Clientbound,
	/// From the client to the server.
	Serverbound,
}

impl Direction {
	fn byte(self) -> u8 {
		match self {
			Direction::Clientbound => 0,
			Direction::Serverbound => 1,
		}
	}

	fn from_byte(byte: u8) -> Option<Self> {
		match byte {
			0 => Some(Direction::Clientbound),
			1 => Some(Direction::Serverbound),
			_ => None,
		}
	}

	/// The sandstone direction (the receiver of the packet).
	fn role(self) -> PacketDirection {
		match self {
			Direction::Clientbound => PacketDirection::CLIENT,
			Direction::Serverbound => PacketDirection::SERVER,
		}
	}
}

/// The data at the start of a recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingInfo {
	/// The protocol version of the server that made the recording.
	pub protocol: i32,
	/// The name of the recorded player.
	pub player_name: String,
	/// The UUID of the recorded player.
	pub player_uuid: Uuid,
	/// The start of the recording, in milliseconds since the Unix epoch.
	pub started_unix_ms: u64,
}

impl RecordingInfo {
	/// The info of a new recording of this player with the protocol of this server, started now.
	pub fn new(player_name: impl Into<String>, player_uuid: Uuid) -> Self {
		Self {
			protocol: ProtocolVerison::latest().get_version_number() as i32,
			player_name: player_name.into(),
			player_uuid,
			started_unix_ms: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64),
		}
	}

	/// True if the recording has the protocol of this server, so its packets can be decoded.
	pub fn is_current_protocol(&self) -> bool {
		self.protocol == ProtocolVerison::latest().get_version_number() as i32
	}
}

/// One recorded packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
	/// The time since the start of the recording.
	pub time: Duration,
	pub direction: Direction,
	/// The packet ID and the data of the packet (not compressed, with no length prefix).
	pub data: Vec<u8>,
}

impl Record {
	/// The packet ID, or `None` if the data does not start with a valid VarInt.
	pub fn packet_id(&self) -> Option<i32> {
		VarInt::mc_deserialize(&mut McDeserializer::new(&self.data)).ok().map(|id| id.0)
	}

	/// Decode the packet (a PLAY packet).
	///
	/// # Errors
	/// If the data is not a valid packet of this protocol version.
	pub fn decode(&self) -> Result<Packet, NetworkError> {
		let length = i32::try_from(self.data.len()).map_err(|_| NetworkError::PacketTooLarge)?;
		let mut buffer = McSerializer::new();
		VarInt(length).mc_serialize(&mut buffer)?;
		buffer.output.extend_from_slice(&self.data);
		let mut deserializer = McDeserializer::new(&buffer.output);
		Ok(Packet::deserialize_state(&mut deserializer, PacketState::PLAY, self.direction.role())?)
	}
}

/// A recording that is read from a file.
#[derive(Debug, Clone)]
pub struct Recording {
	pub info: RecordingInfo,
	/// The packets, in the order of their times.
	pub records: Vec<Record>,
	/// False if the file ended in the middle of a record (for example after a crash of the
	/// server). The records before that point are in `records`.
	pub complete: bool,
}

impl Recording {
	/// Read a recording file. A file that ends in the middle of a record gives the records before
	/// that point and `complete` false.
	///
	/// # Errors
	/// If the file cannot be opened, is not a recording, or has a format version that this
	/// server cannot read.
	pub fn read(path: impl AsRef<Path>) -> Result<Self, RecordingError> {
		let file = File::open(path.as_ref())?;
		Self::from_reader(BufReader::new(file))
	}

	/// Read a recording from a gzip stream.
	///
	/// # Errors
	/// See `read`.
	pub fn from_reader(reader: impl Read) -> Result<Self, RecordingError> {
		let mut reader = GzDecoder::new(reader);
		let info = read_header(&mut reader)?;
		let mut records = Vec::new();
		let complete = loop {
			match read_record(&mut reader) {
				Ok(Some(record)) => records.push(record),
				Ok(None) => break true,
				Err(RecordingError::Io(e)) if e.kind() == ErrorKind::UnexpectedEof => break false,
				Err(e) => return Err(e),
			}
		};
		Ok(Self {
			info,
			records,
			complete,
		})
	}

	/// The time of the last packet.
	pub fn duration(&self) -> Duration {
		self.records.last().map_or(Duration::ZERO, |r| r.time)
	}

	/// The packets in one direction.
	pub fn in_direction(&self, direction: Direction) -> impl Iterator<Item = &Record> {
		self.records.iter().filter(move |r| r.direction == direction)
	}

	/// Write the recording to a gzip stream, in the same format as the recorder.
	///
	/// # Errors
	/// If a write fails.
	pub fn write_to(&self, writer: impl Write) -> Result<(), RecordingError> {
		let mut writer = RecordingWriter::new(writer, &self.info)?;
		for record in &self.records {
			writer.write(record.time, record.direction, &record.data)?;
		}
		writer.finish()?;
		Ok(())
	}
}

/// An error of a recording.
#[derive(Debug)]
pub enum RecordingError {
	/// The connection records already.
	AlreadyRecording,
	/// The file is not a recording.
	NotARecording,
	/// The file has a format version that this server cannot read.
	UnsupportedVersion(u8),
	/// The file has a record that is not valid.
	BadRecord(String),
	Io(std::io::Error),
}

impl Display for RecordingError {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		match self {
			RecordingError::AlreadyRecording => f.write_str("the connection records already"),
			RecordingError::NotARecording => f.write_str("the file is not a packet recording"),
			RecordingError::UnsupportedVersion(v) => write!(f, "the recording has format version {v}, and this server reads version {FORMAT_VERSION}"),
			RecordingError::BadRecord(reason) => write!(f, "the recording has a bad record: {reason}"),
			RecordingError::Io(e) => write!(f, "{e}"),
		}
	}
}

impl std::error::Error for RecordingError {}

impl From<std::io::Error> for RecordingError {
	fn from(e: std::io::Error) -> Self {
		RecordingError::Io(e)
	}
}

fn read_exact<const N: usize>(reader: &mut impl Read) -> std::io::Result<[u8; N]> {
	let mut bytes = [0; N];
	reader.read_exact(&mut bytes)?;
	Ok(bytes)
}

fn read_header(reader: &mut impl Read) -> Result<RecordingInfo, RecordingError> {
	let magic: [u8; 5] = read_exact(reader).map_err(|e| match e.kind() {
		ErrorKind::UnexpectedEof | ErrorKind::InvalidInput | ErrorKind::InvalidData => RecordingError::NotARecording,
		_ => RecordingError::Io(e),
	})?;
	if &magic != MAGIC {
		return Err(RecordingError::NotARecording);
	}
	let [version] = read_exact(reader)?;
	if version != FORMAT_VERSION {
		return Err(RecordingError::UnsupportedVersion(version));
	}
	let protocol = i32::from_le_bytes(read_exact(reader)?);
	let name_len = u16::from_le_bytes(read_exact(reader)?) as usize;
	let mut name = vec![0; name_len];
	reader.read_exact(&mut name)?;
	let player_name = String::from_utf8(name).map_err(|_| RecordingError::BadRecord("the player name is not UTF-8".to_string()))?;
	let player_uuid = Uuid::from_bytes(read_exact(reader)?);
	let started_unix_ms = u64::from_le_bytes(read_exact(reader)?);
	Ok(RecordingInfo {
		protocol,
		player_name,
		player_uuid,
		started_unix_ms,
	})
}

/// The next record, or `None` at the end of the stream.
fn read_record(reader: &mut impl Read) -> Result<Option<Record>, RecordingError> {
	let mut time = [0; 8];
	// The end of the stream is only valid between records.
	let mut read = 0;
	while read < time.len() {
		match reader.read(&mut time[read..]) {
			Ok(0) if read == 0 => return Ok(None),
			Ok(0) => return Err(std::io::Error::from(ErrorKind::UnexpectedEof).into()),
			Ok(n) => read += n,
			Err(e) if e.kind() == ErrorKind::Interrupted => {}
			Err(e) => return Err(e.into()),
		}
	}
	let [direction] = read_exact(reader)?;
	let direction = Direction::from_byte(direction).ok_or_else(|| RecordingError::BadRecord(format!("unknown direction {direction}")))?;
	let len = u32::from_le_bytes(read_exact(reader)?) as usize;
	if len > MAX_RECORD_LEN {
		return Err(RecordingError::BadRecord(format!("a packet of {len} bytes is too large")));
	}
	let mut data = vec![0; len];
	reader.read_exact(&mut data)?;
	Ok(Some(Record {
		time: Duration::from_micros(u64::from_le_bytes(time)),
		direction,
		data,
	}))
}

/// Writes a recording to a gzip stream.
pub struct RecordingWriter<W: Write> {
	encoder: GzEncoder<W>,
	records: u64,
}

impl<W: Write> RecordingWriter<W> {
	/// Write the header.
	///
	/// # Errors
	/// If the write fails or the player name is longer than 65535 bytes.
	pub fn new(writer: W, info: &RecordingInfo) -> Result<Self, RecordingError> {
		let mut encoder = GzEncoder::new(writer, Compression::fast());
		let name = info.player_name.as_bytes();
		let name_len = u16::try_from(name.len()).map_err(|_| RecordingError::BadRecord("the player name is too long".to_string()))?;
		encoder.write_all(MAGIC)?;
		encoder.write_all(&[FORMAT_VERSION])?;
		encoder.write_all(&info.protocol.to_le_bytes())?;
		encoder.write_all(&name_len.to_le_bytes())?;
		encoder.write_all(name)?;
		encoder.write_all(info.player_uuid.as_bytes())?;
		encoder.write_all(&info.started_unix_ms.to_le_bytes())?;
		Ok(Self {
			encoder,
			records: 0,
		})
	}

	/// Write one packet (the packet ID and the data, not compressed).
	///
	/// # Errors
	/// If the write fails or the packet is larger than the limit.
	pub fn write(&mut self, time: Duration, direction: Direction, data: &[u8]) -> Result<(), RecordingError> {
		if data.len() > MAX_RECORD_LEN {
			return Err(RecordingError::BadRecord(format!("a packet of {} bytes is too large", data.len())));
		}
		self.encoder.write_all(&(time.as_micros() as u64).to_le_bytes())?;
		self.encoder.write_all(&[direction.byte()])?;
		self.encoder.write_all(&(data.len() as u32).to_le_bytes())?;
		self.encoder.write_all(data)?;
		self.records += 1;
		Ok(())
	}

	/// The number of packets written.
	pub fn records(&self) -> u64 {
		self.records
	}

	/// Finish the gzip stream and return the writer.
	///
	/// # Errors
	/// If the write fails.
	pub fn finish(self) -> Result<W, RecordingError> {
		Ok(self.encoder.finish()?)
	}
}

/// The packet in a frame of `Frame::encode` or `sandstone::network::encode_frame` (not
/// encrypted): the packet ID and the data, with no length prefix and no compression.
///
/// # Errors
/// If the frame is not valid.
pub fn frame_packet(frame: &[u8], compression: Option<u32>) -> Result<Vec<u8>, RecordingError> {
	let mut outer = McDeserializer::new(frame);
	let length = VarInt::mc_deserialize(&mut outer).map_err(|e| RecordingError::BadRecord(e.to_string()))?;
	let body = usize::try_from(length.0)
		.ok()
		.and_then(|len| frame.get(outer.index..outer.index + len))
		.ok_or_else(|| RecordingError::BadRecord("the frame is shorter than its length".to_string()))?;
	if compression.is_none() {
		return Ok(body.to_vec());
	}
	let mut inner = McDeserializer::new(body);
	let data_length = VarInt::mc_deserialize(&mut inner).map_err(|e| RecordingError::BadRecord(e.to_string()))?;
	let rest = &body[inner.index..];
	if data_length.0 == 0 {
		return Ok(rest.to_vec());
	}
	let data_length = usize::try_from(data_length.0)
		.ok()
		.filter(|len| *len <= MAX_RECORD_LEN)
		.ok_or_else(|| RecordingError::BadRecord(format!("bad data length {}", data_length.0)))?;
	let mut data = Vec::with_capacity(data_length);
	ZlibDecoder::new(rest).take(data_length as u64 + 1).read_to_end(&mut data)?;
	if data.len() != data_length {
		return Err(RecordingError::BadRecord("the frame has a wrong data length".to_string()));
	}
	Ok(data)
}

/// The data of a packet as a record stores it.
///
/// # Errors
/// If the packet cannot be serialized.
pub fn packet_data(packet: &Packet) -> Result<Vec<u8>, RecordingError> {
	let frame = super::encode_frame(packet, None, 0).map_err(|e| RecordingError::BadRecord(e.to_string()))?;
	frame_packet(&frame, None)
}

/// What a finished recording wrote.
#[derive(Debug, Clone)]
pub struct RecordingSummary {
	pub path: PathBuf,
	/// The number of packets.
	pub records: u64,
	/// The time from the start to the stop of the recording.
	pub duration: Duration,
}

/// A recording that was stopped. The writer thread can still write the last packets. Await
/// `finished` (for example with `Scheduler::spawn_async_then`) before the file is read.
#[derive(Debug)]
pub struct StoppedRecording {
	path: PathBuf,
	done: tokio::sync::oneshot::Receiver<Result<RecordingSummary, String>>,
}

impl StoppedRecording {
	/// The file of the recording.
	pub fn path(&self) -> &Path {
		&self.path
	}

	/// Wait until the writer thread closed the file.
	///
	/// # Errors
	/// If the file could not be written. The error is a message.
	pub async fn finished(self) -> Result<RecordingSummary, String> {
		self.done.await.unwrap_or_else(|_| Err("the writer thread stopped".to_string()))
	}
}

/// A packet for the writer thread.
enum Message {
	/// A frame of the connection, with its compression threshold.
	Frame { time: Duration, compression: Option<u32>, bytes: Arc<[u8]> },
	/// A packet in record form.
	Data { time: Duration, direction: Direction, data: Vec<u8> },
}

struct Sink {
	started: Instant,
	path: PathBuf,
	tx: mpsc::Sender<Message>,
	done: Option<tokio::sync::oneshot::Receiver<Result<RecordingSummary, String>>>,
}

/// The recording state of one connection. The game loop starts and stops recordings, and the
/// connection task gives it the packets.
#[derive(Default)]
pub(crate) struct Recorder {
	active: AtomicBool,
	sink: Mutex<Option<Sink>>,
}

impl std::fmt::Debug for Recorder {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Recorder").field("active", &self.is_active()).finish()
	}
}

impl Recorder {
	pub(crate) fn is_active(&self) -> bool {
		self.active.load(Ordering::Relaxed)
	}

	/// Start a writer thread for `path`.
	/// With `areas`, the file gets only the chunks and the block changes in the areas.
	pub(crate) fn start(&self, path: PathBuf, info: RecordingInfo, areas: Option<Vec<ChunkArea>>) -> Result<(), RecordingError> {
		let Ok(mut sink) = self.sink.lock() else {
			return Err(RecordingError::Io(std::io::Error::other("the recorder lock is poisoned")));
		};
		if sink.is_some() {
			return Err(RecordingError::AlreadyRecording);
		}
		let (tx, rx) = mpsc::channel();
		let (done_tx, done_rx) = tokio::sync::oneshot::channel();
		let thread_path = path.clone();
		std::thread::Builder::new()
			.name("packet-recorder".to_string())
			.spawn(move || {
				let result = write_thread(&thread_path, &info, areas.as_deref(), rx);
				if let Err(e) = &result {
					error!("Cannot write the packet recording {}: {e}", thread_path.display());
				}
				let _ = done_tx.send(result);
			})
			.map_err(RecordingError::Io)?;
		*sink = Some(Sink {
			started: Instant::now(),
			path,
			tx,
			done: Some(done_rx),
		});
		self.active.store(true, Ordering::Relaxed);
		Ok(())
	}

	/// Stop the recording. The writer thread writes the packets that it has, then closes the file.
	pub(crate) fn stop(&self) -> Option<StoppedRecording> {
		let mut sink = self.sink.lock().ok()?;
		self.active.store(false, Ordering::Relaxed);
		let mut sink = sink.take()?;
		let done = sink.done.take()?;
		Some(StoppedRecording {
			path: sink.path,
			done,
		})
	}

	fn send(&self, message: impl FnOnce(Duration) -> Message) {
		let Ok(mut sink) = self.sink.lock() else { return };
		let Some(open) = sink.as_ref() else { return };
		if open.tx.send(message(open.started.elapsed())).is_err() {
			// The writer thread failed. It logged the error.
			*sink = None;
			self.active.store(false, Ordering::Relaxed);
		}
	}

	/// Record a frame that the connection writes.
	pub(crate) fn clientbound(&self, frame: &Frame) {
		if self.is_active() {
			self.send(|time| Message::Frame {
				time,
				compression: frame.compression,
				bytes: frame.bytes.clone(),
			});
		}
	}

	/// Record a packet that the connection received.
	pub(crate) fn serverbound(&self, packet: &Packet) {
		if !self.is_active() {
			return;
		}
		match packet_data(packet) {
			Ok(data) => self.send(|time| Message::Data {
				time,
				direction: Direction::Serverbound,
				data,
			}),
			Err(e) => warn!("Cannot record a serverbound packet: {e}"),
		}
	}
}

fn write_thread(path: &Path, info: &RecordingInfo, areas: Option<&[ChunkArea]>, rx: mpsc::Receiver<Message>) -> Result<RecordingSummary, String> {
	let mut last = Duration::ZERO;
	let result = (|| -> Result<u64, RecordingError> {
		if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
			std::fs::create_dir_all(parent)?;
		}
		let mut writer = RecordingWriter::new(BufWriter::new(File::create(path)?), info)?;
		for message in &rx {
			let (time, direction, data) = match message {
				Message::Frame {
					time,
					compression,
					bytes,
				} => match frame_packet(&bytes, compression) {
					Ok(data) => (time, Direction::Clientbound, data),
					Err(e) => {
						warn!("Cannot record a clientbound packet: {e}");
						continue;
					}
				},
				Message::Data {
					time,
					direction,
					data,
				} => (time, direction, data),
			};
			if let Some(areas) = areas
				&& direction == Direction::Clientbound
				&& !in_areas(areas, &data)
			{
				continue;
			}
			last = time;
			writer.write(time, direction, &data)?;
		}
		let records = writer.records();
		writer.finish()?.flush()?;
		Ok(records)
	})();
	// Drop the packets that wait, so the senders see a closed channel.
	drop(rx);
	match result {
		Ok(records) => Ok(RecordingSummary {
			path: path.to_path_buf(),
			records,
			duration: last,
		}),
		Err(e) => Err(e.to_string()),
	}
}

/// True if a clientbound packet is not a chunk or block packet, or is one for a chunk in `areas`.
fn in_areas(areas: &[ChunkArea], data: &[u8]) -> bool {
	let record = Record {
		time: Duration::ZERO,
		direction: Direction::Clientbound,
		data: data.to_vec(),
	};
	// A packet that does not decode is kept, so that the file shows it.
	let Ok(packet) = record.decode() else { return true };
	match packet_chunk(&packet) {
		Some(chunk) => areas.iter().any(|a| a.contains(chunk)),
		None => true,
	}
}

/// The chunk of a chunk or block packet.
fn packet_chunk(packet: &Packet) -> Option<ChunkPos> {
	let block = |x: i64, z: i64| ChunkPos::new((x >> 4) as i32, (z >> 4) as i32);
	Some(match packet {
		Packet::ChunkDataUpdateLight(p) => ChunkPos::new(p.x, p.z),
		Packet::UnloadChunk(p) => ChunkPos::new(p.x, p.z),
		Packet::UpdateLight(p) => ChunkPos::new(p.x_chunk.0, p.y_chunk.0),
		Packet::SectionBlocksUpdate(p) => ChunkPos::new(p.chunk_section_position.section_x(), p.chunk_section_position.section_z()),
		Packet::BlockUpdate(p) => block(p.location.x(), p.location.z()),
		Packet::BlockEntityData(p) => block(p.location.x(), p.location.z()),
		Packet::BlockAction(p) => block(p.location.x(), p.location.z()),
		Packet::SetBlockDestroyStage(p) => block(p.location.x(), p.location.z()),
		Packet::WorldEvent(p) => block(p.location.x(), p.location.z()),
		_ => return None,
	})
}

/// The file name of an automatic recording: the player name, the time, the connection ID and a
/// number that is different for each recording of this server process.
pub(crate) fn session_file(folder: &Path, player: &str, connection: super::ConnectionId) -> PathBuf {
	static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
	let number = NEXT.fetch_add(1, Ordering::Relaxed);
	let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
	let safe: String = player.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
	folder.join(format!("{safe}-{secs}-{}-{number}.{EXTENSION}", connection.0))
}

/// A rectangle of chunks, in one instance or in each instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkArea {
	pub instance: AreaInstance,
	/// The corner with the smallest coordinates.
	pub min: ChunkPos,
	/// The corner with the largest coordinates. The area includes it.
	pub max: ChunkPos,
}

/// The instance of a `ChunkArea`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AreaInstance {
	/// Each instance.
	Any,
	Id(InstanceId),
	/// The instances with this name (`Instance::with_name`).
	Named(String),
}

impl ChunkArea {
	/// The area between two corners (both included), in each instance.
	pub fn new(a: ChunkPos, b: ChunkPos) -> Self {
		Self {
			instance: AreaInstance::Any,
			min: ChunkPos::new(a.x.min(b.x), a.z.min(b.z)),
			max: ChunkPos::new(a.x.max(b.x), a.z.max(b.z)),
		}
	}

	/// The same area, only in this instance.
	pub fn in_instance(mut self, instance: InstanceId) -> Self {
		self.instance = AreaInstance::Id(instance);
		self
	}

	/// The same area, only in the instances with this name.
	pub fn in_named(mut self, name: impl Into<String>) -> Self {
		self.instance = AreaInstance::Named(name.into());
		self
	}

	/// True if the chunk is in the rectangle. The instance is not checked.
	pub fn contains(&self, chunk: ChunkPos) -> bool {
		(self.min.x..=self.max.x).contains(&chunk.x) && (self.min.z..=self.max.z).contains(&chunk.z)
	}

	/// True if the area is in this instance.
	pub fn is_in(&self, instance: InstanceId, name: Option<&str>) -> bool {
		match &self.instance {
			AreaInstance::Any => true,
			AreaInstance::Id(id) => *id == instance,
			AreaInstance::Named(n) => name == Some(n.as_str()),
		}
	}

	/// The area of a `[recording] chunks` entry.
	pub fn from_config(config: &crate::config::ChunkAreaConfig) -> Self {
		let area = Self::new(ChunkPos::new(config.from[0], config.from[1]), ChunkPos::new(config.to[0], config.to[1]));
		match &config.instance {
			Some(name) => area.in_named(name.clone()),
			None => area,
		}
	}
}

/// Which players the server records automatically.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RecordingScope {
	/// No automatic recordings.
	#[default]
	Off,
	/// The whole world: each player, from the join to the quit.
	World,
	/// These players (names or UUIDs), from the join to the quit.
	Players(Vec<String>),
	/// The players in these areas, while they are in an area. The file gets only the chunks and
	/// the block changes of the areas.
	Chunks(Vec<ChunkArea>),
}

impl RecordingScope {
	/// The scope of `[recording]`.
	pub fn from_config(config: &crate::config::RecordingConfig) -> Self {
		match config.mode {
			crate::config::RecordingMode::Off => RecordingScope::Off,
			crate::config::RecordingMode::World => RecordingScope::World,
			crate::config::RecordingMode::Players => RecordingScope::Players(config.players.clone()),
			crate::config::RecordingMode::Chunks => RecordingScope::Chunks(config.chunks.iter().map(ChunkArea::from_config).collect()),
		}
	}

	/// The areas that apply to a player in this place, or `None` if the scope does not record the
	/// player there. `Some` with no areas means the whole world.
	pub(crate) fn areas_for(&self, name: &str, uuid: &Uuid, instance: InstanceId, instance_name: Option<&str>, chunk: ChunkPos) -> Option<Vec<ChunkArea>> {
		match self {
			RecordingScope::Off => None,
			RecordingScope::World => Some(Vec::new()),
			RecordingScope::Players(players) => crate::config::ServerConfig::list_contains(players, name, uuid).then(Vec::new),
			RecordingScope::Chunks(areas) => {
				let here: Vec<ChunkArea> = areas.iter().filter(|a| a.is_in(instance, instance_name)).cloned().collect();
				here.iter().any(|a| a.contains(chunk)).then_some(here)
			}
		}
	}
}

/// The automatic recordings (`GameContext::recording`). The server starts them in the join (for
/// `World` and `Players`) or when a player goes into an area (for `Chunks`), and stops them when
/// the player leaves the scope or quits. A change of `scope` applies in the next tick.
///
/// A recording that a plugin started with `Player::start_recording` is never changed. While it
/// runs, the server does not start an automatic one. If an automatic recording stops for another
/// reason (an error, or a plugin stopped it), the server starts the next one only after the
/// player left the scope.
#[derive(Debug, Default)]
pub struct AutoRecording {
	pub scope: RecordingScope,
	/// The folder of the files.
	pub folder: PathBuf,
	/// The players with an automatic recording.
	pub(crate) active: std::collections::HashMap<crate::player::PlayerId, crate::game::recording::ActiveRecording>,
}

impl AutoRecording {
	/// The automatic recordings of `[recording]`.
	pub fn from_config(config: &crate::config::RecordingConfig) -> Self {
		Self {
			scope: RecordingScope::from_config(config),
			folder: PathBuf::from(&config.folder),
			active: Default::default(),
		}
	}

	/// True if the server started the recording of this player.
	pub fn is_automatic(&self, player: crate::player::PlayerId) -> bool {
		self.active.contains_key(&player)
	}
}

/// Changes the clientbound packets of a recording so that another player (the viewer) can watch
/// them, and shows the recorded player as a player entity (the actor).
///
/// The viewer should have no world of its own while it watches: put it in an empty instance and
/// turn off the chunk sends of the server (`Player::set_chunk_streaming`). Then send it the
/// packets of `clientbound` and `serverbound` in the order of the recording, and the packets of
/// `cleanup` at the end.
///
/// - Only the packets of the world pass: chunks, blocks, entities, sounds, particles and the time
///   of day. The packets for the recorded player itself (health, inventory, menus, chat, the
///   position, the game mode, the login) do not pass.
/// - An entity packet passes only for an entity that the replay spawned. So the viewer's own
///   entity and the entities that the recording did not spawn are safe.
/// - The player list entries of the viewer and of the `keep_players` do not change. A player
///   entity with no entry in the recording gets an entry with no name, so the client shows it.
/// - The actor moves with the movement packets of the recorded player.
#[derive(Debug)]
pub struct ReplayView {
	viewer_entity: i32,
	viewer_uuid: Uuid,
	keep_players: HashSet<Uuid>,
	entities: HashSet<i32>,
	players: HashSet<Uuid>,
	chunks: HashSet<(i32, i32)>,
	actor: Actor,
}

#[derive(Debug)]
struct Actor {
	entity_id: i32,
	uuid: Uuid,
	name: String,
	position: Option<Vec3>,
	yaw: f32,
	pitch: f32,
	on_ground: bool,
	spawned: bool,
}

fn angle(degrees: f32) -> Angle {
	Angle {
		angle: (degrees * 256.0 / 360.0).floor() as i32 as u8,
	}
}

impl ReplayView {
	/// `actor_entity`: a free entity ID for the actor (`GameContext::new_entity_id`).
	/// `actor_name`: the name above the actor, at most 16 characters.
	pub fn new(viewer_entity: i32, viewer_uuid: Uuid, actor_entity: i32, actor_name: impl Into<String>) -> Self {
		let mut name: String = actor_name.into();
		name.truncate(name.char_indices().nth(16).map_or(name.len(), |(i, _)| i));
		Self {
			viewer_entity,
			viewer_uuid,
			keep_players: HashSet::new(),
			entities: HashSet::new(),
			players: HashSet::new(),
			chunks: HashSet::new(),
			actor: Actor {
				entity_id: actor_entity,
				uuid: Uuid::new_v4(),
				name,
				position: None,
				yaw: 0.0,
				pitch: 0.0,
				on_ground: false,
				spawned: false,
			},
		}
	}

	/// Keep the player list entries of these players (for example the online players): the replay
	/// does not add, change or remove them.
	pub fn keep_players(mut self, players: impl IntoIterator<Item = Uuid>) -> Self {
		self.keep_players.extend(players);
		self
	}

	/// The entity ID of the actor.
	pub fn actor_entity(&self) -> i32 {
		self.actor.entity_id
	}

	/// The position of the actor (the recorded player), or `None` before the recording showed it.
	pub fn actor_position(&self) -> Option<Vec3> {
		self.actor.position
	}

	/// The number of chunks that the viewer has from the replay.
	pub fn chunk_count(&self) -> usize {
		self.chunks.len()
	}

	/// The number of entities that the viewer has from the replay (without the actor).
	pub fn entity_count(&self) -> usize {
		self.entities.len()
	}

	fn tracked(&self, entity: i32) -> bool {
		entity != self.viewer_entity && self.entities.contains(&entity)
	}

	fn keeps(&self, uuid: &Uuid) -> bool {
		*uuid == self.viewer_uuid || self.keep_players.contains(uuid)
	}

	/// The packet for the viewer, or `None` if the packet must not go to the viewer.
	pub fn clientbound(&mut self, packet: Packet) -> Vec<Packet> {
		let mut out = Vec::new();
		match packet {
			// The world.
			Packet::BundleDelimiter(_)
			| Packet::BlockEntityData(_)
			| Packet::BlockAction(_)
			| Packet::BlockUpdate(_)
			| Packet::ChunkBatchStart(_)
			| Packet::ChunkBatchFinished(_)
			| Packet::ChunkBiomes(_)
			| Packet::UpdateLight(_)
			| Packet::SectionBlocksUpdate(_)
			| Packet::WorldEvent(_)
			| Packet::ParticlePacket(_)
			| Packet::SoundEffect(_)
			| Packet::SetBlockDestroyStage(_)
			| Packet::SetCenterChunk(_)
			| Packet::UpdateTime(_) => out.push(packet),
			Packet::ChunkDataUpdateLight(p) => {
				self.chunks.insert((p.x, p.z));
				out.push(Packet::ChunkDataUpdateLight(p));
			}
			Packet::UnloadChunk(p) => {
				self.chunks.remove(&(p.x, p.z));
				out.push(Packet::UnloadChunk(p));
			}
			Packet::Explosion(mut p) => {
				// The push is for the recorded player.
				p.player_delta_velocity = PrefixedOptional::new(None);
				out.push(Packet::Explosion(p));
			}
			// The entities.
			Packet::SpawnEntity(p) => {
				if p.entity_id.0 != self.viewer_entity && p.entity_id.0 != self.actor.entity_id {
					// The client shows a player only with a player list entry. A recording that
					// started after the join has no entries of the players that were online.
					let uuid = p.entity_uuid;
					if p.typ.0 == EntityType::player().id() && !self.keeps(&uuid) && self.players.insert(uuid) {
						out.push(player_info(uuid, String::new()));
					}
					self.entities.insert(p.entity_id.0);
					out.push(Packet::SpawnEntity(p));
				}
			}
			Packet::RemoveEntities(p) => {
				let ids: Vec<VarInt> = p.entities.slice().iter().copied().filter(|id| self.entities.remove(&id.0)).collect();
				if !ids.is_empty() {
					out.push(Packet::RemoveEntities(RemoveEntitiesPacket::new(PrefixedArray::new(ids))));
				}
			}
			Packet::SetPassengers(mut p) => {
				if self.tracked(p.entity_id.0) {
					let passengers: Vec<VarInt> = p.passengers.slice().iter().copied().filter(|id| self.tracked(id.0)).collect();
					p.passengers = PrefixedArray::new(passengers);
					out.push(Packet::SetPassengers(p));
				}
			}
			Packet::PickupItem(p) => {
				if self.tracked(p.collected_entity_id.0) {
					self.entities.remove(&p.collected_entity_id.0);
					out.push(Packet::PickupItem(p));
				}
			}
			Packet::LinkEntries(p) => {
				if self.tracked(p.attached_id) {
					out.push(Packet::LinkEntries(p));
				}
			}
			Packet::EntityEvent(p) => {
				if self.tracked(p.entity_id) {
					out.push(Packet::EntityEvent(p));
				}
			}
			other => {
				if let Some(id) = entity_of(&other) {
					if self.tracked(id) {
						out.push(other);
					}
				} else {
					self.player_info(other, &mut out);
				}
			}
		}
		out
	}

	/// The player list packets (the client shows a player entity only with an entry) and the
	/// position of the recorded player. Other packets do not pass.
	fn player_info(&mut self, packet: Packet, out: &mut Vec<Packet>) {
		match packet {
			Packet::PlayerInfoUpdate(mut p) => {
				let entries: Vec<PlayerInfoEntry> = std::mem::take(&mut p.data.entries).into_iter().filter(|e| !self.keeps(&e.uuid)).collect();
				for entry in &entries {
					if entry.actions.add_player.is_some() {
						self.players.insert(entry.uuid);
					}
				}
				if !entries.is_empty() {
					p.data.entries = entries;
					out.push(Packet::PlayerInfoUpdate(p));
				}
			}
			Packet::PlayerInfoRemove(p) => {
				let uuids: Vec<Uuid> = p.players.slice().iter().copied().filter(|u| self.players.remove(u)).collect();
				if !uuids.is_empty() {
					out.push(Packet::PlayerInfoRemove(PlayerInfoRemovePacket::new(PrefixedArray::new(uuids))));
				}
			}
			// A teleport of the recorded player (an absolute one).
			Packet::SyncPlayerPosition(p) if p.flags == TeleportFlags::default() => {
				self.move_actor(Vec3::new(p.x, p.y, p.z), Some((p.yaw, p.pitch)), false, out);
			}
			_ => {}
		}
	}

	/// The packets that show what the recorded player did: the movement and the arm swings.
	pub fn serverbound(&mut self, packet: &Packet) -> Vec<Packet> {
		let mut out = Vec::new();
		match packet {
			Packet::SetPlayerPosition(p) => self.move_actor(Vec3::new(p.x, p.y, p.z), None, p.flags.on_ground(), &mut out),
			Packet::SetPlayerPositionRotation(p) => self.move_actor(Vec3::new(p.x, p.y, p.z), Some((p.yaw, p.pitch)), p.flags.on_ground(), &mut out),
			Packet::SetPlayerRotation(p) => {
				if let Some(position) = self.actor.position {
					self.move_actor(position, Some((p.yaw, p.pitch)), p.flags.on_ground(), &mut out);
				}
			}
			Packet::Punch(_) if self.actor.spawned => {
				out.push(Packet::EntityAnimation(EntityAnimationPacket::new(VarInt(self.actor.entity_id), 0)));
			}
			_ => {}
		}
		out
	}

	fn move_actor(&mut self, position: Vec3, rotation: Option<(f32, f32)>, on_ground: bool, out: &mut Vec<Packet>) {
		if !position.is_finite() {
			return;
		}
		if let Some((yaw, pitch)) = rotation.filter(|(y, p)| y.is_finite() && p.is_finite()) {
			self.actor.yaw = yaw;
			self.actor.pitch = pitch.clamp(-90.0, 90.0);
		}
		self.actor.position = Some(position);
		self.actor.on_ground = on_ground;
		let id = VarInt(self.actor.entity_id);
		if !self.actor.spawned {
			self.actor.spawned = true;
			out.push(actor_info(&self.actor));
			out.push(Packet::SpawnEntity(SpawnEntityPacket::new(
				id,
				self.actor.uuid,
				VarInt(EntityType::player().id()),
				position.x,
				position.y,
				position.z,
				LpVec3 {
					x: 0.0,
					y: 0.0,
					z: 0.0,
				},
				angle(self.actor.pitch),
				angle(self.actor.yaw),
				angle(self.actor.yaw),
				VarInt(0),
			)));
			return;
		}
		out.push(Packet::EntityPositionSync(EntityPositionSyncPacket::new(
			id,
			PositionPath::Linear(TripleDouble {
				x: position.x,
				y: position.y,
				z: position.z,
			}),
			self.actor.yaw,
			self.actor.pitch,
			on_ground,
		)));
		out.push(Packet::SetHeadRotation(SetHeadRotationPacket::new(id, angle(self.actor.yaw))));
	}

	/// The packets that remove the chunks, entities, player list entries and the actor of the
	/// replay from the viewer. The view forgets them.
	pub fn cleanup(&mut self) -> Vec<Packet> {
		let mut out = Vec::new();
		let mut entities: Vec<VarInt> = self.entities.drain().map(VarInt).collect();
		let mut players: Vec<Uuid> = self.players.drain().collect();
		if std::mem::take(&mut self.actor.spawned) {
			entities.push(VarInt(self.actor.entity_id));
			players.push(self.actor.uuid);
		}
		if !entities.is_empty() {
			out.push(Packet::RemoveEntities(RemoveEntitiesPacket::new(PrefixedArray::new(entities))));
		}
		if !players.is_empty() {
			out.push(Packet::PlayerInfoRemove(PlayerInfoRemovePacket::new(PrefixedArray::new(players))));
		}
		for (x, z) in self.chunks.drain() {
			out.push(Packet::UnloadChunk(UnloadChunkPacket::new(z, x)));
		}
		out
	}
}

/// The player list entry of the actor.
fn actor_info(actor: &Actor) -> Packet {
	player_info(actor.uuid, actor.name.clone())
}

/// A player list entry with a name and no skin, not in the tab list.
fn player_info(uuid: Uuid, name: String) -> Packet {
	// Add player (0x01) and update listed (0x08).
	Packet::PlayerInfoUpdate(PlayerInfoUpdatePacket::new(PlayerInfoUpdateData {
		actions: EnumSet::from_raw(0x01 | 0x08),
		entries: vec![PlayerInfoEntry {
			uuid,
			actions: PlayerAction {
				add_player: Some(AddPlayerData {
					name,
					properties: PrefixedArray::new(vec![]),
				}),
				initialize_chat: None,
				update_game_mode: None,
				update_listed: Some(false),
				update_latency: None,
				update_display_name: None,
				update_list_priority: None,
				update_hat: None,
			},
		}],
	}))
}

/// The entity of the entity packets that `ReplayView` lets pass for spawned entities.
fn entity_of(packet: &Packet) -> Option<i32> {
	let id = match packet {
		Packet::EntityAnimation(p) => p.entity_id,
		Packet::DamageEvent(p) => p.entity_id,
		Packet::EntityPositionSync(p) => p.entity_id,
		Packet::UpdateEntityPosition(p) => p.entity_id,
		Packet::UpdateEntityPostitionRotation(p) => p.entity_id,
		Packet::UpdateEntityRotation(p) => p.entity_id,
		Packet::MoveMinecartAlongTrack(p) => p.entity_id,
		Packet::SetHeadRotation(p) => p.entity_id,
		Packet::SetEntityMetadata(p) => p.entity_id,
		Packet::SetEntityVelocity(p) => p.entity_id,
		Packet::SetEquipment(p) => p.entity_id,
		Packet::HurtAnimation(p) => p.entity_id,
		Packet::UpdateAttributes(p) => p.entity_id,
		Packet::EntityEffect(p) => p.entity_id,
		Packet::RemoveEntityEffect(p) => p.entity_id,
		Packet::SwingAnimation(p) => p.entity_id,
		Packet::EntitySoundEffect(p) => p.entity_id,
		Packet::SynchronizeVehiclePosition(p) => p.entity_id,
		_ => return None,
	};
	Some(id.0)
}

#[cfg(test)]
mod tests {
	use super::*;
	use sandstone::protocol::packets::{BlockUpdatePacket, SetHealthPacket, SystemChatMessagePacket};
	use sandstone::protocol_types::datatypes::chat::TextComponent;

	fn info() -> RecordingInfo {
		RecordingInfo {
			started_unix_ms: 1_000,
			..RecordingInfo::new("Steve", Uuid::from_u128(7))
		}
	}

	fn chat(text: &str) -> Packet {
		SystemChatMessagePacket::new(TextComponent::new(text), false).into()
	}

	#[test]
	fn a_recording_round_trips_and_a_cut_file_keeps_its_records() {
		let packets = [chat("hello"), chat(&"a".repeat(5000))];
		let mut bytes = Vec::new();
		let mut writer = RecordingWriter::new(&mut bytes, &info()).unwrap();
		for (i, packet) in packets.iter().enumerate() {
			writer.write(Duration::from_millis(i as u64 * 50), Direction::Clientbound, &packet_data(packet).unwrap()).unwrap();
		}
		writer.finish().unwrap();

		let recording = Recording::from_reader(bytes.as_slice()).unwrap();
		assert!(recording.complete);
		assert_eq!(recording.info, info());
		assert!(recording.info.is_current_protocol());
		assert_eq!(recording.duration(), Duration::from_millis(50));
		let decoded: Vec<Packet> = recording.records.iter().map(|r| r.decode().unwrap()).collect();
		assert_eq!(decoded, packets);
		assert_eq!(recording.records[0].packet_id(), Some(packets[0].packet_id().0));

		let mut again = Vec::new();
		recording.write_to(&mut again).unwrap();
		assert_eq!(Recording::from_reader(again.as_slice()).unwrap().records, recording.records);

		// A file without its end: the decoder reads what it can.
		let mut raw = Vec::new();
		GzDecoder::new(bytes.as_slice()).read_to_end(&mut raw).unwrap();
		raw.truncate(raw.len() - 10);
		let mut cut = Vec::new();
		let mut encoder = GzEncoder::new(&mut cut, Compression::fast());
		encoder.write_all(&raw).unwrap();
		encoder.finish().unwrap();
		let partial = Recording::from_reader(cut.as_slice()).unwrap();
		assert!(!partial.complete);
		assert_eq!(partial.records.len(), 1);

		assert!(matches!(Recording::from_reader(&b"not a recording"[..]), Err(RecordingError::NotARecording)));
	}

	#[test]
	fn compressed_and_plain_frames_give_the_same_packet() {
		for packet in [chat("short"), chat(&"b".repeat(4000))] {
			let expected = packet_data(&packet).unwrap();
			for threshold in [None, Some(256)] {
				let frame = Frame::encode(&packet, threshold).unwrap();
				assert_eq!(frame_packet(frame.bytes(), threshold).unwrap(), expected);
			}
		}
	}

	#[test]
	fn serverbound_records_decode_as_serverbound_packets() {
		let packet = Packet::SetPlayerPosition(sandstone::protocol::packets::SetPlayerPositionPacket::new(
			1.0,
			2.0,
			3.0,
			sandstone::protocol::packets::packet_parts::PlayerPositionFlags::new(true, false),
		));
		let record = Record {
			time: Duration::ZERO,
			direction: Direction::Serverbound,
			data: packet_data(&packet).unwrap(),
		};
		assert_eq!(record.decode().unwrap(), packet);
	}

	#[tokio::test]
	async fn the_recorder_writes_both_directions_to_a_file() {
		let folder = std::env::temp_dir().join(format!("scaffolding-recording-{}", Uuid::new_v4()));
		let path = folder.join("test.screc");
		let recorder = Recorder::default();
		recorder.clientbound(&Frame::encode(&chat("before"), None).unwrap());
		recorder.start(path.clone(), info(), None).unwrap();
		assert!(matches!(recorder.start(path.clone(), info(), None), Err(RecordingError::AlreadyRecording)));
		recorder.clientbound(&Frame::encode(&chat(&"c".repeat(3000)), Some(256)).unwrap());
		recorder.serverbound(&Packet::Punch(sandstone::protocol::packets::PunchPacket::new()));
		let stopped = recorder.stop().unwrap();
		recorder.clientbound(&Frame::encode(&chat("after"), None).unwrap());
		assert!(recorder.stop().is_none());
		let summary = stopped.finished().await.unwrap();
		assert_eq!(summary.records, 2);

		let recording = Recording::read(&path).unwrap();
		let directions: Vec<Direction> = recording.records.iter().map(|r| r.direction).collect();
		assert_eq!(directions, [Direction::Clientbound, Direction::Serverbound]);
		assert_eq!(recording.records[0].decode().unwrap(), chat(&"c".repeat(3000)));
		assert!(matches!(recording.records[1].decode().unwrap(), Packet::Punch(_)));
		let _ = std::fs::remove_dir_all(folder);
	}

	#[tokio::test]
	async fn a_recording_of_chunk_areas_keeps_only_their_chunk_packets() {
		let folder = std::env::temp_dir().join(format!("scaffolding-recording-{}", Uuid::new_v4()));
		let path = folder.join("areas.screc");
		let recorder = Recorder::default();
		let area = ChunkArea::new(ChunkPos::new(1, 1), ChunkPos::new(-1, -1));
		assert_eq!(area.min, ChunkPos::new(-1, -1));
		recorder.start(path.clone(), info(), Some(vec![area])).unwrap();
		let block = |x: i64, z: i64| Packet::BlockUpdate(BlockUpdatePacket::new(sandstone::protocol_types::datatypes::game_types::Position::new(x, 0, z), VarInt(1)));
		let unload = |x: i32, z: i32| Packet::UnloadChunk(UnloadChunkPacket::new(z, x));
		for packet in [block(5, -16), block(32, 0), unload(-1, 1), unload(2, 0), chat("kept")] {
			recorder.clientbound(&Frame::encode(&packet, None).unwrap());
		}
		recorder.stop().unwrap().finished().await.unwrap();
		let recording = Recording::read(&path).unwrap();
		let decoded: Vec<Packet> = recording.records.iter().map(|r| r.decode().unwrap()).collect();
		assert_eq!(decoded, [block(5, -16), unload(-1, 1), chat("kept")]);
		let _ = std::fs::remove_dir_all(folder);
	}

	#[test]
	fn a_scope_selects_the_players_and_the_areas() {
		let uuid = Uuid::from_u128(9);
		let instance = InstanceId::default();
		let chunk = ChunkPos::new(0, 0);
		assert!(RecordingScope::Off.areas_for("Steve", &uuid, instance, None, chunk).is_none());
		assert_eq!(RecordingScope::World.areas_for("Steve", &uuid, instance, None, chunk), Some(vec![]));
		let players = RecordingScope::Players(vec![uuid.to_string()]);
		assert!(players.areas_for("Alex", &uuid, instance, None, chunk).is_some());
		assert!(players.areas_for("Alex", &Uuid::from_u128(1), instance, None, chunk).is_none());

		let config = crate::config::RecordingConfig {
			mode: crate::config::RecordingMode::Chunks,
			chunks: vec![crate::config::ChunkAreaConfig {
				instance: Some("arena".into()),
				from: [4, 4],
				to: [0, 0],
			}],
			..Default::default()
		};
		let scope = RecordingScope::from_config(&config);
		assert_eq!(scope.areas_for("Steve", &uuid, instance, Some("arena"), ChunkPos::new(2, 3)).map(|a| a.len()), Some(1));
		assert!(scope.areas_for("Steve", &uuid, instance, Some("lobby"), ChunkPos::new(2, 3)).is_none());
		assert!(scope.areas_for("Steve", &uuid, instance, Some("arena"), ChunkPos::new(5, 3)).is_none());
	}

	#[test]
	fn a_recorded_player_with_no_entry_gets_one_and_loses_it_in_the_cleanup() {
		let kept = Uuid::from_u128(2);
		let mut view = ReplayView::new(5, Uuid::from_u128(1), 100, "Recorded").keep_players([kept]);
		let spawn = |id: i32, uuid: Uuid| {
			Packet::SpawnEntity(SpawnEntityPacket::new(
				VarInt(id),
				uuid,
				VarInt(EntityType::player().id()),
				0.0,
				0.0,
				0.0,
				LpVec3 {
					x: 0.0,
					y: 0.0,
					z: 0.0,
				},
				angle(0.0),
				angle(0.0),
				angle(0.0),
				VarInt(0),
			))
		};
		assert!(matches!(view.clientbound(spawn(7, Uuid::from_u128(3))).as_slice(), [Packet::PlayerInfoUpdate(_), Packet::SpawnEntity(_)]));
		// An online player has its own entry.
		assert!(matches!(view.clientbound(spawn(8, kept)).as_slice(), [Packet::SpawnEntity(_)]));
		match view.cleanup().as_slice() {
			[Packet::RemoveEntities(e), Packet::PlayerInfoRemove(p)] => {
				assert_eq!(e.entities.slice().len(), 2);
				assert_eq!(p.players.slice(), &[Uuid::from_u128(3)]);
			}
			other => panic!("{other:?}"),
		}
	}

	#[test]
	fn the_view_passes_the_world_and_the_spawned_entities_only() {
		let viewer = 5;
		let mut view = ReplayView::new(viewer, Uuid::from_u128(1), 100, "Recorded").keep_players([Uuid::from_u128(2)]);
		let block = Packet::BlockUpdate(BlockUpdatePacket::new(sandstone::protocol_types::datatypes::game_types::Position::new(0, 0, 0), VarInt(1)));
		assert_eq!(view.clientbound(block.clone()), [block]);
		assert!(view.clientbound(chat("private")).is_empty());
		assert!(view.clientbound(Packet::SetHealth(SetHealthPacket::new(1.0, VarInt(1), 1.0))).is_empty());

		let spawn = |id: i32| {
			Packet::SpawnEntity(SpawnEntityPacket::new(
				VarInt(id),
				Uuid::from_u128(id as u128),
				VarInt(1),
				0.0,
				0.0,
				0.0,
				LpVec3 {
					x: 0.0,
					y: 0.0,
					z: 0.0,
				},
				angle(0.0),
				angle(0.0),
				angle(0.0),
				VarInt(0),
			))
		};
		let step = |id: i32| Packet::SetHeadRotation(SetHeadRotationPacket::new(VarInt(id), angle(0.0)));
		// The viewer's own entity does not spawn, and its moves do not pass.
		assert!(view.clientbound(spawn(viewer)).is_empty());
		assert!(view.clientbound(step(viewer)).is_empty());
		// An entity that the recording did not spawn does not move.
		assert!(view.clientbound(step(9)).is_empty());
		assert_eq!(view.clientbound(spawn(9)).len(), 1);
		assert_eq!(view.clientbound(step(9)).len(), 1);
		assert_eq!(view.entity_count(), 1);

		let remove = Packet::RemoveEntities(RemoveEntitiesPacket::new(PrefixedArray::new(vec![VarInt(viewer), VarInt(9)])));
		match view.clientbound(remove).as_slice() {
			[Packet::RemoveEntities(p)] => assert_eq!(p.entities.slice(), &[VarInt(9)]),
			other => panic!("{other:?}"),
		}

		// The actor appears with the first movement, then moves.
		let flags = sandstone::protocol::packets::packet_parts::PlayerPositionFlags::new(true, false);
		let moved = view.serverbound(&Packet::SetPlayerPosition(sandstone::protocol::packets::SetPlayerPositionPacket::new(1.0, 2.0, 3.0, flags)));
		assert!(matches!(moved.as_slice(), [Packet::PlayerInfoUpdate(_), Packet::SpawnEntity(_)]));
		let moved = view.serverbound(&Packet::SetPlayerPosition(sandstone::protocol::packets::SetPlayerPositionPacket::new(2.0, 2.0, 3.0, flags)));
		assert!(matches!(moved.as_slice(), [Packet::EntityPositionSync(_), Packet::SetHeadRotation(_)]));
		assert_eq!(view.actor_position(), Some(Vec3::new(2.0, 2.0, 3.0)));

		// The actor goes with the cleanup.
		let cleanup = view.cleanup();
		match cleanup.as_slice() {
			[Packet::RemoveEntities(p), Packet::PlayerInfoRemove(_)] => assert_eq!(p.entities.slice(), &[VarInt(100)]),
			other => panic!("{other:?}"),
		}
		assert!(view.cleanup().is_empty());
	}
}
