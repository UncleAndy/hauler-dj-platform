//! A checked-out pool of model sessions.
//!
//! One ONNX session is not safe to run from several workers at once, and one session per process also
//! serializes the GPU stages of a parallel batch. This pool keeps up to `jobs` independent sessions,
//! lends each caller one session, and returns it for the next caller; sessions are created lazily.

use std::sync::{Condvar, Mutex};

struct PoolState<S> {
    jobs: usize,
    total: usize,
    idle: Vec<S>,
}

pub struct ModelPool<S> {
    state: Mutex<PoolState<S>>,
    ready: Condvar,
}

impl<S: Default + Send> Default for ModelPool<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: Default + Send> ModelPool<S> {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(PoolState {
                jobs: 1,
                total: 0,
                idle: Vec::new(),
            }),
            ready: Condvar::new(),
        }
    }

    /// Set how many sessions may exist at once. Called at startup before the first analysis.
    pub fn set_jobs(&self, jobs: usize) {
        let jobs = jobs.max(1);
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.jobs = jobs;
        if state.idle.len() > jobs {
            let extra = state.idle.len() - jobs;
            state.idle.truncate(jobs);
            state.total = state.total.saturating_sub(extra);
        }
        self.ready.notify_all();
    }

    /// Drop idle sessions so the next calls reload their weights (after a model install/removal).
    pub fn invalidate(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let dropped = state.idle.len();
        state.idle.clear();
        state.total = state.total.saturating_sub(dropped);
        self.ready.notify_all();
    }

    /// Create and initialize every configured session up front.
    ///
    /// Model loading happens outside the pool lock, so a batch command can fail loudly at startup
    /// (for example when two GPU sessions do not fit in VRAM) instead of discovering it mid-run.
    pub fn preload(&self, mut init: impl FnMut(&mut S)) {
        let (jobs, total) = {
            let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            (state.jobs, state.total)
        };
        let need = jobs.saturating_sub(total);
        if need == 0 {
            return;
        }
        let mut created = Vec::with_capacity(need);
        for _ in 0..need {
            let mut session = S::default();
            init(&mut session);
            created.push(session);
        }
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        for session in created {
            if state.total < state.jobs {
                state.total += 1;
                state.idle.push(session);
            }
        }
        self.ready.notify_all();
    }

    pub fn with_session<T>(&self, work: impl FnOnce(&mut S) -> T) -> T {
        let mut session = self.checkout();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&mut session)));
        self.release(session);
        match result {
            Ok(value) => value,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    fn checkout(&self) -> S {
        loop {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(session) = state.idle.pop() {
                return session;
            }
            if state.total < state.jobs {
                state.total += 1;
                return S::default();
            }
            state = self
                .ready
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
            if let Some(session) = state.idle.pop() {
                return session;
            }
        }
    }

    fn release(&self, session: S) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.idle.len() < state.jobs {
            state.idle.push(session);
        } else {
            state.total = state.total.saturating_sub(1);
        }
        self.ready.notify_one();
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::ModelPool;

    #[derive(Default)]
    struct Session {
        value: usize,
    }

    #[test]
    fn pool_lends_one_session_per_worker_and_reuses_it() {
        let pool = ModelPool::<Session>::new();
        pool.set_jobs(2);
        let first = pool.with_session(|session| {
            session.value += 1;
            session.value
        });
        let second = pool.with_session(|session| {
            session.value += 1;
            session.value
        });
        assert_eq!((first, second), (1, 2));
        let ids = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        std::thread::scope(|scope| {
            for _ in 0..2 {
                let ids = std::sync::Arc::clone(&ids);
                let barrier = std::sync::Arc::clone(&barrier);
                let pool = &pool;
                scope.spawn(move || {
                    barrier.wait();
                    pool.with_session(|session| {
                        session.value += 1;
                        ids.lock().unwrap().push(session.value);
                    });
                });
            }
            barrier.wait();
        });
        assert_eq!(ids.lock().unwrap().len(), 2);
    }
}
