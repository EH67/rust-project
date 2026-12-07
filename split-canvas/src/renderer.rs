//! Parallel renderer: one worker thread per half, each owning that half's
//! [`HalfWriter`]. Strokes for a half are drawn in the order they are
//! submitted. A snapshot borrows both writers back from the workers, after each
//! has finished every job queued before the request, so it contains exactly
//! the strokes submitted before it (see the snapshot protocol in `SAFETY.md`).
//!
//! Everything here is safe code on top of `split_framebuffer`.
use crate::{
    protocol::{Half, Stroke},
    rasterizer::Framebuffer,
    split_framebuffer::{HalfWriter, SplitFramebuffer},
};
use std::{
    sync::mpsc,
    thread::{self, JoinHandle},
};
use tokio::sync::oneshot;

const WORKER_GONE: &str = "renderer worker stopped";

enum Job {
    Apply(Stroke),
    Clear,
    /// Send the writer to the requester, then wait for it to come back.
    Lend {
        give: oneshot::Sender<HalfWriter>,
        back: mpsc::Receiver<HalfWriter>,
    },
}

struct Worker {
    jobs: Option<mpsc::Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn spawn(writer: HalfWriter) -> Result<Self, &'static str> {
        let (jobs, queue) = mpsc::channel();
        let name = format!("render-{:?}", writer.half()).to_lowercase();
        let thread = thread::Builder::new()
            .name(name)
            .spawn(move || work(writer, queue))
            .map_err(|_| "cannot start renderer thread")?;
        Ok(Self {
            jobs: Some(jobs),
            thread: Some(thread),
        })
    }

    fn send(&self, job: Job) -> Result<(), &'static str> {
        self.jobs
            .as_ref()
            .and_then(|jobs| jobs.send(job).ok())
            .ok_or(WORKER_GONE)
    }

    /// Wait until the worker has finished all earlier jobs and handed over its
    /// writer. Return the writer and the channel to give it back on.
    async fn borrow(&self) -> Result<(HalfWriter, mpsc::Sender<HalfWriter>), &'static str> {
        let (give, receive) = oneshot::channel();
        let (back, waiting) = mpsc::channel();
        self.send(Job::Lend {
            give,
            back: waiting,
        })?;
        let writer = receive.await.map_err(|_| WORKER_GONE)?;
        Ok((writer, back))
    }
}

fn work(mut writer: HalfWriter, queue: mpsc::Receiver<Job>) {
    while let Ok(job) = queue.recv() {
        match job {
            // Strokes were validated by the round; an invalid one draws nothing.
            Job::Apply(stroke) => {
                let _ = writer.apply(&stroke);
            }
            Job::Clear => writer.clear(),
            Job::Lend { give, back } => match give.send(writer) {
                Ok(()) => match back.recv() {
                    Ok(returned) => writer = returned,
                    // The borrower kept or dropped it; this worker is finished.
                    Err(_) => return,
                },
                // The requester gave up before receiving; keep the writer.
                Err(unsent) => writer = unsent,
            },
        }
    }
}

/// Owns the shared framebuffer's two workers. Dropping it stops and joins them.
pub struct ParallelRenderer {
    width: u32,
    height: u32,
    workers: [Worker; 2],
}

impl ParallelRenderer {
    pub fn new(width: u32, height: u32) -> Result<Self, &'static str> {
        let frame = SplitFramebuffer::new(width, height)?;
        let left = frame.claim(Half::Left).ok_or("left half already claimed")?;
        let right = frame
            .claim(Half::Right)
            .ok_or("right half already claimed")?;
        Ok(Self {
            width,
            height,
            workers: [Worker::spawn(left)?, Worker::spawn(right)?],
        })
    }

    fn worker(&self, half: Half) -> &Worker {
        match half {
            Half::Left => &self.workers[0],
            Half::Right => &self.workers[1],
        }
    }

    /// Queue a stroke for its half. Strokes of one half are drawn in this order.
    pub fn submit(&self, half: Half, stroke: Stroke) -> Result<(), &'static str> {
        self.worker(half).send(Job::Apply(stroke))
    }

    /// Queue a clear of both halves, after every stroke already queued.
    pub fn clear(&self) -> Result<(), &'static str> {
        for worker in &self.workers {
            worker.send(Job::Clear)?;
        }
        Ok(())
    }

    /// The picture after every job queued so far, as a safe framebuffer.
    pub async fn snapshot(&self) -> Result<Framebuffer, &'static str> {
        let (left, left_back) = self.workers[0].borrow().await?;
        let (right, right_back) = self.workers[1].borrow().await?;
        let pixels = HalfWriter::snapshot(&left, &right);
        let _ = left_back.send(left);
        let _ = right_back.send(right);
        Framebuffer::from_rgba(self.width, self.height, pixels?)
    }
}

impl Drop for ParallelRenderer {
    fn drop(&mut self) {
        // Closing the job channels ends each worker's loop; then wait for both.
        for worker in &mut self.workers {
            worker.jobs.take();
        }
        for worker in &mut self.workers {
            if let Some(thread) = worker.thread.take() {
                let _ = thread.join();
            }
        }
    }
}
