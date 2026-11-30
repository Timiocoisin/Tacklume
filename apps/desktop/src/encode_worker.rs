//! Bounded background encode queue — no async runtime, no resident pool.

use std::path::PathBuf;
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use tacklume_output::encode::{encode_to_file, EncodeOptions, ImageFormat};
use tacklume_output::image::OwnedImage;

const QUEUE_CAP: usize = 4;

pub enum EncodeJob {
    Png {
        image: OwnedImage,
        path: PathBuf,
    },
    Jpeg {
        image: OwnedImage,
        path: PathBuf,
        quality: f32,
    },
    Shutdown,
}

pub struct BoundedEncodeWorker {
    tx: SyncSender<EncodeJob>,
    join: Option<JoinHandle<()>>,
    pub last_error: Arc<Mutex<Option<String>>>,
    pub completed: Arc<Mutex<u64>>,
}

impl BoundedEncodeWorker {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::sync_channel::<EncodeJob>(QUEUE_CAP);
        let last_error = Arc::new(Mutex::new(None));
        let completed = Arc::new(Mutex::new(0u64));
        let err_c = last_error.clone();
        let done_c = completed.clone();
        let join = thread::spawn(move || {
            while let Ok(job) = rx.recv() {
                match job {
                    EncodeJob::Shutdown => break,
                    EncodeJob::Png { image, path } => {
                        match encode_to_file(
                            &image,
                            &path,
                            &EncodeOptions {
                                format: ImageFormat::Png,
                                ..Default::default()
                            },
                        ) {
                            Ok(_) => *done_c.lock().unwrap() += 1,
                            Err(e) => *err_c.lock().unwrap() = Some(e),
                        }
                    }
                    EncodeJob::Jpeg {
                        image,
                        path,
                        quality,
                    } => {
                        match encode_to_file(
                            &image,
                            &path,
                            &EncodeOptions {
                                format: ImageFormat::Jpeg,
                                jpeg_quality: quality,
                            },
                        ) {
                            Ok(_) => *done_c.lock().unwrap() += 1,
                            Err(e) => *err_c.lock().unwrap() = Some(e),
                        }
                    }
                }
            }
        });
        Self {
            tx,
            join: Some(join),
            last_error,
            completed,
        }
    }

    pub fn try_enqueue(&self, job: EncodeJob) -> Result<(), String> {
        self.tx
            .try_send(job)
            .map_err(|e| format!("encode queue full/closed: {e}"))
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.send(EncodeJob::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for BoundedEncodeWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}
