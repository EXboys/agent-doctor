pub mod claude_code;
pub mod codex;
pub mod deepseek_harness;
pub mod hermes;
pub mod json_settings;
pub mod openclaw;

pub(crate) use claude_code::{
    probe_deep as claude_code_probe_deep, probe_schema as schema_claude_code,
};
pub(crate) use codex::{probe_deep as codex_probe_deep, probe_schema as schema_codex};
pub(crate) use deepseek_harness::{
    probe_deep as deepseek_harness_probe_deep, probe_schema as schema_deepseek_harness,
};
pub(crate) use hermes::{probe_deep, probe_schema as schema_hermes};
pub(crate) use json_settings::{
    probe_deep_noop, probe_deep_workbuddy as workbuddy_probe_deep,
    probe_schema_antigravity as schema_antigravity, probe_schema_cursor as schema_cursor,
    probe_schema_pi as schema_pi, probe_schema_qoder as schema_qoder,
    probe_schema_workbuddy as schema_workbuddy, probe_schema_zcode as schema_zcode,
};
pub(crate) use openclaw::{probe_deep as openclaw_probe_deep, probe_schema as schema_openclaw};
