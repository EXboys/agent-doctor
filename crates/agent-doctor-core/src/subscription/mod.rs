//! Named subscription accounts on this computer (team edition).
//!
//! Login files and Gemini keys stay in per-account directories and the local
//! secrets file. This module does not talk to an external control plane.

mod gemini;
mod login;
mod pool;
mod sandbox;

pub use gemini::save_gemini_key;
pub use login::start_subscription_login;
pub use pool::{
    forget_reported_subscription, list_subscription_pool, load_reported_subscriptions,
    reclaim_subscription, remember_reported_subscription, set_subscription_cap,
    set_subscription_disabled, set_subscription_proxy, ReportedSubscription, SubscriptionPoolRow,
};
pub use sandbox::{
    run_enabled_sandbox, sandbox_config, sandbox_enabled, sandbox_launch, set_sandbox_account,
    set_sandbox_enabled, SandboxConfig, SandboxReport,
};
