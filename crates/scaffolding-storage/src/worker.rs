//! `Storage`: the handle of the storage worker thread.

use crate::store::KeyValueStore;
use log::{error, warn};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use tokio::sync::oneshot;

type Job = Box<dyn FnOnce(&mut dyn KeyValueStore) + Send>;

enum Message {
	Job(Job),
	Stop,
}

struct Inner {
	tx: Mutex<Option<mpsc::Sender<Message>>>,
	thread: Mutex<Option<JoinHandle<()>>>,
	closed: AtomicBool,
}

/// The handle of a store on its own worker thread. The worker runs the requests one at a time,
/// in the order that they were sent, so a read after a write gets the new value. Each request
/// gives its result through a channel (`run`).
///
/// The clones of a `Storage` use the same worker. `StoragePlugin` keeps one in
/// `ctx.resources`; the functions at the crate root use it.
#[derive(Clone)]
pub struct Storage {
	inner: Arc<Inner>,
}

impl Storage {
	/// Start a worker thread for `store`.
	pub fn spawn(store: impl KeyValueStore) -> std::io::Result<Self> {
		Self::spawn_boxed(Box::new(store))
	}

	/// The same as `spawn`, for a store in a box.
	pub fn spawn_boxed(store: Box<dyn KeyValueStore>) -> std::io::Result<Self> {
		let (tx, rx) = mpsc::channel::<Message>();
		let thread = std::thread::Builder::new().name("scaffolding-storage".into()).spawn(move || work(store, rx))?;
		Ok(Self {
			inner: Arc::new(Inner {
				tx: Mutex::new(Some(tx)),
				thread: Mutex::new(Some(thread)),
				closed: AtomicBool::new(false),
			}),
		})
	}

	/// Run `f` with the store on the worker thread. The receiver gets the result. After `close`,
	/// the receiver gets an error at once.
	pub fn run<T: Send + 'static>(&self, f: impl FnOnce(&mut dyn KeyValueStore) -> anyhow::Result<T> + Send + 'static) -> oneshot::Receiver<anyhow::Result<T>> {
		let (reply, rx) = oneshot::channel();
		let job: Job = Box::new(move |store| {
			// The game loop can stop waiting for the result, so a closed channel is not an error.
			let _ = reply.send(f(store));
		});
		let sent = self.inner.tx.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|tx| tx.send(Message::Job(job)));
		match sent {
			Some(Ok(())) => {}
			Some(Err(mpsc::SendError(message))) => fail(message),
			None => {
				let (reply, rx) = oneshot::channel();
				let _ = reply.send(Err(anyhow::anyhow!("the storage is closed")));
				return rx;
			}
		}
		rx
	}

	/// True after `close`.
	pub fn is_closed(&self) -> bool {
		self.inner.closed.load(Ordering::Acquire)
	}

	/// Stop the worker after the requests that it has now, and wait until it stops. The store
	/// flushes its writes. New requests fail. A second call does nothing.
	pub fn close(&self) {
		if self.inner.closed.swap(true, Ordering::AcqRel) {
			return;
		}
		if let Some(tx) = self.inner.tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
			let _ = tx.send(Message::Stop);
		}
		if let Some(thread) = self.inner.thread.lock().unwrap_or_else(|e| e.into_inner()).take()
			&& thread.join().is_err()
		{
			error!("The storage worker thread failed");
		}
	}
}

/// The worker stopped: the job of a message that it did not get gives an error.
fn fail(message: Message) {
	if let Message::Job(_) = message {
		// Dropping the job drops its reply sender, so the receiver gets an error.
		warn!("The storage worker stopped, so a storage request is lost");
	}
}

fn work(mut store: Box<dyn KeyValueStore>, rx: mpsc::Receiver<Message>) {
	while let Ok(message) = rx.recv() {
		match message {
			Message::Job(job) => {
				// A store that panics loses that request, and the worker continues.
				if std::panic::catch_unwind(AssertUnwindSafe(|| job(store.as_mut()))).is_err() {
					error!("A storage request panicked");
				}
			}
			Message::Stop => break,
		}
	}
	if let Err(e) = store.flush() {
		error!("Cannot flush the storage: {e:#}");
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::store::MemoryStore;

	#[tokio::test]
	async fn requests_run_in_order_and_close_flushes() {
		let memory = MemoryStore::new();
		let storage = Storage::spawn(memory.clone()).unwrap();
		let write = storage.run(|s| s.set("ns", "k", b"v"));
		let read = storage.run(|s| s.get("ns", "k"));
		write.await.unwrap().unwrap();
		assert_eq!(read.await.unwrap().unwrap(), Some(b"v".to_vec()));
		let panics = storage.run::<()>(|_| panic!("a test panic"));
		assert!(panics.await.is_err(), "the reply sender is dropped");
		let after = storage.run(|s| s.keys("ns"));
		assert_eq!(after.await.unwrap().unwrap(), ["k"], "the worker continues after a panic");

		storage.close();
		assert!(storage.is_closed());
		storage.close();
		let closed = storage.run(|s| s.keys("ns"));
		assert!(closed.await.unwrap().is_err());
		assert_eq!(memory.value("ns", "k"), Some(b"v".to_vec()));
	}
}
