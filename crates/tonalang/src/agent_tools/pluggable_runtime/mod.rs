//! Pluggable `agy-bridge` [`Runtime`](agy_bridge::agent::Runtime) registry (supporting in-process
//! `flm-agy-bridge::FlmRuntime` / `ferrisLM`) plus a pure-Rust `OpenAI`/`ferrisLM`
//! `/v1/chat/completions` multi-turn tool-calling client fallback (`OpenAiCompatibleToolClient`).

mod openai_http;

use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, OnceLock, RwLock},
};

pub use openai_http::{
    OpenAiCompatibleToolClient, is_openai_v1_endpoint_url, probe_llm_models_over_tcp,
};

/// Boxed future returning a type-erased [`ErasedAgyAgent`] handle.
pub type BoxedAgentFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Arc<dyn ErasedAgyAgent>, agy_bridge::Error>> + Send + 'a>>;
/// Boxed future returning a streaming [`agy_bridge::ChatResponseHandle`].
pub type BoxedChatFuture<'a> = Pin<
    Box<dyn Future<Output = Result<agy_bridge::ChatResponseHandle, agy_bridge::Error>> + Send + 'a>,
>;
/// Boxed future returning `Result<(), agy_bridge::Error>`.
pub type BoxedUnitFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(), agy_bridge::Error>> + Send + 'a>>;

/// Type-erased `agy_bridge::agent::AgentHandle<R>` allowing `super::live_registry` to cache and
/// stream from any [`agy_bridge::agent::Runtime`] (including `flm_agy_bridge::FlmRuntime`).
pub trait ErasedAgyAgent: Send + Sync {
    /// Starts a streaming chat turn on the underlying `AgentHandle<R>`.
    fn chat_str<'a>(&'a self, prompt: &'a str) -> BoxedChatFuture<'a>;

    /// Interrupts an in-flight turn on the underlying `AgentHandle<R>`.
    fn cancel_agent(&self) -> BoxedUnitFuture<'_>;

    /// Shuts down the underlying `AgentHandle<R>`.
    fn shutdown_agent(&self) -> BoxedUnitFuture<'_>;
}

impl<R> ErasedAgyAgent for agy_bridge::agent::AgentHandle<R>
where
    R: agy_bridge::agent::Runtime + 'static,
{
    fn chat_str<'a>(&'a self, prompt: &'a str) -> BoxedChatFuture<'a> {
        Box::pin(async move { self.chat(prompt).await })
    }

    fn cancel_agent(&self) -> BoxedUnitFuture<'_> {
        Box::pin(async move { self.cancel().await })
    }

    fn shutdown_agent(&self) -> BoxedUnitFuture<'_> {
        Box::pin(async move { self.shutdown().await })
    }
}

/// Type-erased `agy_bridge::AgyBridge<R>` factory for constructing Co-Producer agents with custom
/// `#[llm_tool]` workspace registries.
pub trait ErasedAgyBridge: Send + Sync {
    /// Builds a configured Co-Producer agent bound to `tools`.
    fn create_erased_agent(
        &self,
        config: agy_bridge::AgentConfig,
        tools: llm_tool::ToolRegistry,
    ) -> BoxedAgentFuture<'_>;
}

impl<R> ErasedAgyBridge for agy_bridge::AgyBridge<R>
where
    R: agy_bridge::agent::Runtime + 'static,
{
    fn create_erased_agent(
        &self,
        config: agy_bridge::AgentConfig,
        tools: llm_tool::ToolRegistry,
    ) -> BoxedAgentFuture<'_> {
        Box::pin(async move {
            let built = self.agent(config).tools(tools).await?;
            let erased: Arc<dyn ErasedAgyAgent> = Arc::new(built);
            Ok(erased)
        })
    }
}

fn custom_bridge_slot() -> &'static RwLock<Option<Arc<dyn ErasedAgyBridge>>> {
    static SLOT: OnceLock<RwLock<Option<Arc<dyn ErasedAgyBridge>>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

/// Installs a custom [`agy_bridge::AgyBridge<R>`] as the process-wide Co-Producer agent backend.
///
/// Supports `flm_agy_bridge::flm_bridge()` from `ferrisLM` and clears cached `DefaultRuntime`
/// session handles so subsequent turns use the new runtime immediately.
pub fn install_coproducer_agy_bridge<R>(bridge: agy_bridge::AgyBridge<R>)
where
    R: agy_bridge::agent::Runtime + 'static,
{
    let erased: Arc<dyn ErasedAgyBridge> = Arc::new(bridge);
    *custom_bridge_slot()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(erased);
    super::live_registry::evict_all_cached_live_agents();
}

/// Convenience wrapper installing any [`agy_bridge::agent::Runtime`] (such as
/// `flm_agy_bridge::FlmRuntime::new()`) directly into [`agy_bridge::AgyBridge::new`].
pub fn install_coproducer_agy_runtime<R>(runtime: R)
where
    R: agy_bridge::agent::Runtime + 'static,
{
    install_coproducer_agy_bridge(agy_bridge::AgyBridge::new(Arc::new(runtime)));
}

/// Clears any custom installed `AgyBridge<R>`, restoring the default `agy_bridge::AgyBridge` +
/// pure-Rust `/v1/chat/completions` fallback behavior.
pub fn reset_coproducer_agy_bridge() {
    *custom_bridge_slot()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    super::live_registry::evict_all_cached_live_agents();
}

/// Returns `true` when an explicit custom [`agy_bridge::AgyBridge<R>`] runtime has been installed.
#[must_use]
pub fn has_custom_coproducer_agy_bridge() -> bool {
    custom_bridge_slot()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_some()
}

pub fn active_erased_agy_bridge() -> Result<Arc<dyn ErasedAgyBridge>, String> {
    static DEFAULT_BRIDGE: OnceLock<Result<Arc<dyn ErasedAgyBridge>, String>> = OnceLock::new();
    let custom_opt = custom_bridge_slot()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if let Some(custom) = custom_opt {
        return Ok(custom);
    }
    DEFAULT_BRIDGE
        .get_or_init(|| {
            #[cfg(feature = "flm-agent")]
            {
                let erased: Arc<dyn ErasedAgyBridge> = Arc::new(flm_agy_bridge::flm_bridge());
                Ok(erased)
            }
            #[cfg(not(feature = "flm-agent"))]
            {
                agy_bridge::AgyBridge::builder()
                    .build()
                    .map(|b| {
                        let erased: Arc<dyn ErasedAgyBridge> = Arc::new(b);
                        erased
                    })
                    .map_err(|e| format!("Failed to build shared AgyBridge: {e}"))
            }
        })
        .clone()
}
