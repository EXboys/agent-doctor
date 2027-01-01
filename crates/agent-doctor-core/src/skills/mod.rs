//! Pluggable skills download sources (TeamUps default, custom / local).

mod custom;
mod install;
pub mod inventory;
pub(crate) mod local;
mod mall;
mod publish;
mod resolve;
mod resources;
mod sync_router;
mod teamups;
mod teamups_auth;
mod teamups_channel;
mod teamups_schedules;

pub use install::{
    install_local_skills, remove_local_skill, skill_roots, SkillInstallError, SkillInstallReport,
};
pub use inventory::{
    list_skills_inventory, list_skills_inventory_with_options, mount_synced_skills,
    skill_mount_runtime_ids, unmount_synced_skills, SkillAgentUsage, SkillInventoryItem,
    SkillMountOptions, SkillMountReport, SkillsInventoryOptions, SkillsInventoryReport,
};
pub use mall::{install_teamups_mall_item, list_teamups_mall_catalog};
pub use publish::{publish_skills_for_turn, repair_skill_links, repair_skill_links_at_launch};
pub use resolve::{
    load_local_skills_layout, resolve_cached_skill_dir, resolve_skills_source,
    save_skills_source_override, LocalSkillsLayout, ResolvedSkillsSource,
};
pub use resources::{fetch_free_resources, install_builtin_free_resources, install_free_resource};
pub use sync_router::{execute_skills_sync, SkillSyncOutcome, SkillsSyncOptions, SyncReport};
pub use teamups::{
    TeamupsCatalogItem, TeamupsClient, TeamupsMallCatalog, TeamupsPackManifest, TeamupsSkillEntry,
};
pub(crate) use teamups_auth::saved_teamups_provider_credentials;
pub use teamups_auth::{
    cached_teamups_account_identity, poll_teamups_login, sign_out_teamups, start_teamups_login,
    teamups_account_status, teamups_voice_ticket, TeamupsAccountStatus, TeamupsIatUrl,
    TeamupsLiveStatus, TeamupsLoginPoll, TeamupsLoginPollStatus, TeamupsLoginStart,
    TeamupsOfficialStatus, TeamupsVoiceTicket,
};
pub use teamups_channel::{
    clean_reply_images, parse_channel_auto_allow, parse_channel_choices, parse_channel_stop,
    parse_teamups_channel_job, parse_teamups_channel_sync, read_reply_image, read_reply_image_in,
    set_teamups_channel_enabled, set_teamups_channel_node_enabled,
    set_teamups_channel_node_relax_enabled, set_teamups_channel_since,
    set_teamups_transcript_clear_pending, set_teamups_transcript_sync_enabled,
    teamups_channel_auth, teamups_channel_client_id, teamups_channel_computer_name,
    teamups_channel_enabled, teamups_channel_heard, teamups_channel_hello,
    teamups_channel_node_enabled, teamups_channel_node_relax_enabled, teamups_channel_presence,
    teamups_channel_reply, teamups_channel_signed_in, teamups_channel_since,
    teamups_channel_transcript_clear_frame, teamups_channel_transcript_frame,
    teamups_channel_ws_url, teamups_transcript_clear_pending, teamups_transcript_sync_enabled,
    TeamupsChannelFile, TeamupsChannelJob, REPLY_IMAGE_DATA_MAX, REPLY_IMAGE_MAX,
};
pub use teamups_schedules::{
    teamups_computers, teamups_create_schedule, teamups_decide_proactive_plan,
    teamups_delete_schedule, teamups_pool_channel_auth, teamups_proactive_plans,
    teamups_run_schedule, teamups_schedules, teamups_server_clock_offset_ms,
    teamups_update_schedule, teamups_upsert_proactive_plan, TeamupsComputer, TeamupsProactivePlan,
    TeamupsProactiveProposal, TeamupsRunOutcome, TeamupsSchedule, TeamupsScheduleInput,
};

use anyhow::Result;
use serde_json::Value;

/// Common interface for remote (or local-noop) skills sync backends.
pub trait SkillsSyncSource: Send + Sync {
    fn kind(&self) -> crate::store::SkillsSourceKind;
    fn base_url(&self) -> &str;
    fn fetch_manifest(&self, pack_or_bundle_id: &str, runtime_target: &str) -> Result<Value>;
    fn download_skill_zip(&self, pack_or_bundle_id: &str, skill_id: &str) -> Result<Vec<u8>>;
}
