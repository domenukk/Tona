use alloc::{string::String, vec::Vec};
use core::sync::atomic::AtomicU64;

use crossbeam_channel::{Receiver, Sender};

use super::jit_compiler::{JitChain, compile_chain_with_stage_states};
use crate::graph::DenseNodeId;

#[derive(Debug)]
pub struct JitCompileRequest {
    pub chain: Vec<DenseNodeId>,
    pub sequence: u64,
    pub wrappers: Vec<Option<usize>>,
}

#[derive(Debug)]
pub struct JitCompileResult {
    pub chain: Vec<DenseNodeId>,
    pub sequence: u64,
    pub jit_chain: Result<alloc::boxed::Box<JitChain>, String>,
}

#[derive(Debug)]
pub enum JitWorkerMessage {
    Compile(JitCompileRequest),
    Drop(alloc::boxed::Box<JitChain>),
    DropChainKey(Vec<DenseNodeId>, alloc::boxed::Box<JitChain>),
    DropResult(JitCompileResult),
}

#[derive(Debug)]
pub struct AsyncJitCompiler {
    pub tx: Sender<JitWorkerMessage>,
    pub rx: Receiver<JitCompileResult>,
    pub sequence_counter: AtomicU64,
}

impl Default for AsyncJitCompiler {
    fn default() -> Self {
        Self::new()
    }
}

const JIT_CHANNEL_CAPACITY: usize = 1024;
const JIT_WORKER_THREAD_NAME: &str = "tona-jit-compiler";

impl AsyncJitCompiler {
    /// Attempts to spawn a background `AsyncJitCompiler` worker thread.
    ///
    /// # Errors
    ///
    /// Returns the OS [`std::io::Error`] if spawning the JIT compiler thread fails.
    pub fn try_new() -> std::io::Result<Self> {
        let (req_tx, req_rx) = crossbeam_channel::bounded::<JitWorkerMessage>(JIT_CHANNEL_CAPACITY);
        let (res_tx, res_rx) = crossbeam_channel::bounded::<JitCompileResult>(JIT_CHANNEL_CAPACITY);

        std::thread::Builder::new()
            .name(JIT_WORKER_THREAD_NAME.into())
            .spawn(move || {
                while let Ok(msg) = req_rx.recv() {
                    match msg {
                        JitWorkerMessage::Compile(req) => {
                            let result = compile_chain_with_stage_states(&req.wrappers)
                                .map(alloc::boxed::Box::new);
                            let res = JitCompileResult {
                                chain: req.chain,
                                sequence: req.sequence,
                                jit_chain: result,
                            };
                            // if receiver (audio thread) dropped, the JIT worker exits cleanly
                            if res_tx.send(res).is_err() {
                                break;
                            }
                        }
                        JitWorkerMessage::Drop(chain) => {
                            drop(chain);
                        }
                        JitWorkerMessage::DropChainKey(key, chain) => {
                            drop(key);
                            drop(chain);
                        }
                        JitWorkerMessage::DropResult(res) => {
                            drop(res);
                        }
                    }
                }
            })?;

        Ok(Self {
            tx: req_tx,
            rx: res_rx,
            sequence_counter: AtomicU64::new(1),
        })
    }

    /// Creates a new `AsyncJitCompiler`, spawning a background compiler thread.
    ///
    /// If OS thread creation fails, logs the error and returns a disconnected
    /// compiler handle so the audio engine continues running via interpreter fallback.
    #[must_use]
    pub fn new() -> Self {
        match Self::try_new() {
            Ok(compiler) => compiler,
            Err(err) => {
                crate::logging::error!(
                    "Failed to spawn JIT compiler thread: {err}; continuing with interpreter fallback"
                );
                let (req_tx, _dropped_req_rx) =
                    crossbeam_channel::bounded::<JitWorkerMessage>(JIT_CHANNEL_CAPACITY);
                let (_dropped_res_tx, res_rx) =
                    crossbeam_channel::bounded::<JitCompileResult>(JIT_CHANNEL_CAPACITY);
                Self {
                    tx: req_tx,
                    rx: res_rx,
                    sequence_counter: AtomicU64::new(1),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    #[test]
    fn async_jit_compiler_try_new_compiles_single_node_and_reports_empty_err() {
        let compiler = AsyncJitCompiler::try_new().expect("JIT worker spawns");
        compiler
            .tx
            .send(JitWorkerMessage::Compile(JitCompileRequest {
                chain: vec![0],
                sequence: 7,
                wrappers: vec![None],
            }))
            .expect("send valid compile request");
        let ok_res = compiler
            .rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("receive valid compile result");
        assert_eq!(ok_res.sequence, 7);
        assert!(ok_res.jit_chain.is_ok());

        compiler
            .tx
            .send(JitWorkerMessage::Compile(JitCompileRequest {
                chain: Vec::new(),
                sequence: 8,
                wrappers: Vec::new(),
            }))
            .expect("send empty compile request");
        let err_res = compiler
            .rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("receive empty compile result");
        assert_eq!(err_res.sequence, 8);
        assert!(err_res.jit_chain.is_err());
    }
}
