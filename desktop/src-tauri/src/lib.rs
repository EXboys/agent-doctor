// Rebuild this crate (and re-embed Info.plist via generate_context!) whenever
// desktop/src-tauri/Info.plist changes. Without this, `tauri:dev` can keep a
// stale binary that lacks NSSpeechRecognitionUsageDescription and TCC-aborts.
#[cfg(target_os = "macos")]
const _: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/info_plist.stamp"));

mod app_theme;
mod ask_place;
mod channel_link;
mod commands;
mod computer_esc_stop;
mod computer_point_overlay;
mod desktop_context_tray;
mod dock;
mod dock_anchor;
mod dock_context;
mod dock_drag;
mod dock_main_autofold;
#[cfg(target_os = "macos")]
mod drag_pasteboard;
mod exec_host;
mod frontend_load;
mod island;
mod l1_watcher;
mod launcher_mode;
#[cfg(test)]
mod lib_tests;
mod link_mirror;
mod link_place;
mod link_prompt;
mod link_remote;
mod link_session;
mod live_duplex;
mod live_instant;
mod live_tasks;
#[cfg(target_os = "macos")]
mod macos_activation;
mod pool_dispatch;
mod prompt_log;
mod quit;
mod speech;
mod startup;
mod state;
mod steer_state;
mod task_events;
mod task_runs;
mod task_runs_store;
mod teamups_login;
mod tray;
mod turn_stamp;
mod voice_ptt;
mod windows;

pub(crate) use tray::{rebuild_tray_menu, remember_tray_health, update_tray_tooltip};

use commands::*;
use island::{
    current_island_shot_command, current_island_view_command, island_claim_keyboard_command,
    island_clear_shot_command, island_enabled_command, island_follow_drag_command,
    island_forget_shot_command, island_hide_when_idle_command, island_open_session_command,
    island_pin_command, island_place_chip_command, island_restore_command,
    island_send_text_command, island_set_content_height_command, island_set_enabled_command,
    island_set_hide_when_idle_command, island_set_hover_command, island_set_reading_command,
    island_shot_preview_command, publish_island_snapshot_command,
};
use quit::{confirm_app_quit_command, dismiss_quit_prompt_command, quit_prompt_pending_command};
use windows::{
    close_ask_window_command, close_diagnose_window_command, close_resources_window_command,
    companion_windows_state_command, focus_main_tab_command, hide_main_window_command,
    open_ask_window_command, open_cluster_board_window_command, open_diagnose_window_command,
    open_llama_board_window_command, open_resources_window_command, resize_main_window_command,
};

pub fn run() {
    if link_remote::maybe_run_remote_exec_cli() {
        return;
    }
    launcher_mode::apply_release_generation_env();
    match launcher_mode::detect_launcher_run_mode() {
        launcher_mode::LauncherRunMode::SmokeTest => {
            launcher_mode::run_smoke_test_app();
            return;
        }
        launcher_mode::LauncherRunMode::ReadySignal(path) => {
            std::env::set_var(
                "AGENT_DOCTOR_LAUNCHER_READY_PATH",
                path.display().to_string(),
            );
        }
        launcher_mode::LauncherRunMode::Normal => {}
    }
    // File drags reach the window library before our page. A missing or
    // odd filenames list used to abort the process on the main thread.
    #[cfg(target_os = "macos")]
    drag_pasteboard::keep_file_drags_from_aborting();
    #[cfg(target_os = "macos")]
    macos_activation::install();
    agent_doctor_core::quiet_system_error_dialogs();
    // Opened from the Dock, the app has none of the proxy variables in the
    // user's shell rc. Read them now so the first ask already has them.
    agent_doctor_core::proxy::warm();
    agent_doctor_mcp::register_browser_mcp_wire_backend();
    agent_doctor_repair::register();
    let skip_single = std::env::var_os("AGENT_DOCTOR_SKIP_SINGLE_INSTANCE").is_some();
    let mut builder = tauri::Builder::default();
    if !skip_single {
        builder = builder
            // Single-instance stays first so a second launch (shortcut or
            // agent-doctor://) reaches this process. Deep-link must follow it
            // so that URL is turned into the login handoff.
            .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
                windows::show_main_window(app);
            }));
    }
    builder = builder
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init());

    #[cfg(any(target_os = "macos", windows, target_os = "linux"))]
    {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }

    builder
        .setup(startup::configure_app)
        .invoke_handler(tauri::generate_handler![
            run_sync_command,
            list_subscription_pool_command,
            set_subscription_disabled_command,
            reclaim_subscription_command,
            set_subscription_cap_command,
            set_subscription_proxy_command,
            save_gemini_key_command,
            sandbox_config_command,
            set_sandbox_account_command,
            set_sandbox_enabled_command,
            start_subscription_login_command,
            list_skills_inventory_command,
            skill_mount_runtime_ids_command,
            list_teamups_mall_catalog_command,
            start_teamups_login_command,
            poll_teamups_login_command,
            teamups_account_status_command,
            teamups_schedules_command,
            teamups_clock_offset_ms_command,
            teamups_create_schedule_command,
            teamups_update_schedule_command,
            teamups_toggle_schedule_command,
            teamups_delete_schedule_command,
            teamups_run_schedule_command,
            teamups_proactive_plans_command,
            teamups_upsert_proactive_plan_command,
            teamups_decide_proactive_plan_command,
            proactive_gate_check_command,
            proactive_brain_config_get_command,
            proactive_brain_config_save_command,
            proactive_dispatch_preview_command,
            proactive_dispatch_run_command,
            proactive_local_state_get_command,
            proactive_dispatch_ledger_save_command,
            proactive_schedule_bindings_save_command,
            teamups_computers_command,
            teamups_dispatch_pool_command,
            teamups_channel_client_id_command,
            polish_schedule_prompt_command,
            task_backup_create_command,
            task_backup_finish_command,
            task_backup_info_command,
            task_backup_restore_command,
            ui_custom_load_command,
            ui_custom_save_command,
            ui_custom_apply_prompt_command,
            ui_custom_agent_merge_command,
            ui_custom_resolve_update_command,
            ui_custom_undo_command,
            ui_custom_reset_command,
            ui_custom_save_user_css_command,
            ui_custom_set_user_css_enabled_command,
            ui_custom_clear_user_css_command,
            list_custom_commands_command,
            open_custom_commands_dir_command,
            sign_out_teamups_command,
            install_teamups_mall_item_command,
            install_teamups_resource_command,
            computer_use_access_command,
            computer_use_prompt_command,
            list_mcp_inventory_command,
            mcp_status_command,
            mcp_configure_command,
            mcp_diagnose_wire_command,
            mount_synced_skills_command,
            unmount_synced_skills_command,
            get_personal_provider_status_command,
            list_personal_providers_command,
            get_video_config_command,
            select_video_provider_command,
            set_video_model_command,
            verify_video_key_command,
            upsert_personal_provider_command,
            delete_personal_provider_command,
            activate_personal_provider_command,
            verify_personal_provider_command,
            token_usage_by_day_command,
            apply_personal_provider_command,
            get_cluster_status_command,
            start_local_cluster_command,
            cancel_cluster_install_command,
            stop_cluster_command,
            activate_cluster_model_command,
            scan_lan_clusters_command,
            scan_llama_peers_command,
            connect_remote_cluster_command,
            heal_local_cluster_command,
            set_cluster_pairing_code_command,
            set_cluster_backend_command,
            set_cluster_model_source_command,
            set_llama_peer_hosts_command,
            native_account_status_command,
            refresh_subscription_models_command,
            use_native_subscription_command,
            resign_native_subscription_command,
            sign_out_native_subscription_command,
            open_browser_url_command,
            use_current_service_command,
            get_mode_status_command,
            get_product_edition_command,
            switch_to_personal_mode_command,
            switch_to_team_mode_command,
            wire_browser_mcp_command,
            wire_computer_mcp_command,
            rewire_current_mode_command,
            run_doctor_command,
            cached_doctor_report_command,
            app_theme::set_app_theme_command,
            list_installed_ask_agents_command,
            check_runtime_versions_command,
            list_profiles_command,
            list_workspaces_command,
            list_agent_memory_command,
            compare_agent_memory_command,
            preview_agent_memory_sync_command,
            apply_agent_memory_sync_command,
            init_workspace_command,
            use_workspace_command,
            set_workspace_title_command,
            remove_workspace_command,
            workspace_status_command,
            workspace_doctor_command,
            workspace_fix_command,
            list_workspace_dir_command,
            find_workspace_path_command,
            read_workspace_file_command,
            write_workspace_file_command,
            knowledge_pages_command,
            knowledge_save_order_command,
            knowledge_read_page_command,
            knowledge_read_rules_command,
            knowledge_prepare_command,
            knowledge_import_command,
            skill_install_command,
            skill_remove_command,
            read_skill_doc_command,
            list_project_subagents_command,
            save_project_subagent_command,
            delete_project_subagent_command,
            knowledge_add_source_command,
            knowledge_save_page_command,
            knowledge_delete_page_command,
            knowledge_clear_command,
            knowledge_context_command,
            knowledge_sync_command,
            list_remote_hosts_command,
            list_remote_host_rows_command,
            list_remote_projects_command,
            bootstrap_remote_host_command,
            add_remote_host_command,
            add_remote_project_command,
            remove_remote_host_command,
            remove_remote_project_command,
            probe_remote_host_command,
            run_remote_doctor_command,
            nearby_sharing_command,
            set_nearby_sharing_command,
            this_computer_name_command,
            list_nearby_computers_command,
            pending_nearby_asks_command,
            answer_nearby_ask_command,
            use_nearby_computer_command,
            set_wan_share_command,
            account_link_status_command,
            connect_account_computer_command,
            connect_linked_host_command,
            disconnect_linked_host_command,
            list_linked_host_status_command,
            linked_list_workspaces_command,
            linked_init_workspace_command,
            linked_list_dir_command,
            linked_list_project_dir_command,
            linked_read_file_command,
            linked_write_file_command,
            linked_workspace_doctor_command,
            linked_workspace_fix_command,
            linked_ping_command,
            linked_agent_places_command,
            set_linked_agent_place_command,
            use_profile_command,
            get_hermes_model_command,
            set_hermes_model_command,
            apply_profile_model_command,
            run_repair_preview_command,
            probe_runtime_live_command,
            probe_current_service_command,
            run_repair_execute_command,
            deep_diagnose_chat_command,
            cancel_deep_diagnose_command,
            ad_debug_dump_command,
            ad_debug_write_command,
            deep_repair_command,
            run_browser_smoke_command,
            run_repair_rollback_command,
            install_runtime_command,
            submit_install_input_command,
            uninstall_runtime_command,
            open_path_command,
            runtime_catalog_command,
            open_session_command,
            open_ask_window_command,
            close_ask_window_command,
            open_resources_window_command,
            close_resources_window_command,
            hide_main_window_command,
            companion_windows_state_command,
            open_diagnose_window_command,
            close_diagnose_window_command,
            open_cluster_board_window_command,
            open_llama_board_window_command,
            focus_main_tab_command,
            resize_main_window_command,
            prewarm_prompt_session_command,
            start_prompt_session_command,
            cancel_prompt_session_command,
            steer_prompt_session_command,
            list_prompt_runs_command,
            list_task_runs_command,
            exec_host::reattach_exec_host_turns_command,
            live_instant::try_instant_live_task_command,
            cancel_task_run_command,
            replay_prompt_asks_command,
            resolve_permission_session_command,
            report_prompt_log_command,
            report_feedback_command,
            speech_capability_command,
            voice_cloud_ready_command,
            speech_dictate_command,
            speech_cancel_dictation_command,
            voice_listen_start_command,
            voice_listen_stop_command,
            voice_speak_command,
            voice_speak_stop_command,
            computer_get_mode,
            computer_set_mode,
            computer_get_companion,
            computer_set_companion,
            computer_live_state,
            computer_stop_runs,
            voice_ptt_toggle,
            voice_ptt_cancel,
            voice_ptt_set_route,
            voice_ptt_state,
            live_duplex_get_prefs,
            live_duplex_set_prefs,
            live_duplex_state,
            live_duplex_start,
            live_duplex_stop,
            live_task_reply,
            live_task_report,
            live_duplex_set_muted,
            live_duplex_test_aec,
            live_duplex_key_status,
            live_duplex_save_key,
            computer_get_privacy,
            computer_set_privacy,
            computer_get_app_notes,
            computer_add_app_note,
            computer_remove_app_note,
            computer_clear_app_notes,
            computer_clear_app_hints,
            computer_list_skill_drafts,
            computer_save_skill_draft,
            computer_list_saved_skills,
            computer_delete_saved_skill,
            computer_set_app_notes_enabled,
            computer_get_whisper_local,
            computer_set_whisper_local,
            computer_probe_whisper_local,
            computer_recent_clocks,
            computer_get_readiness,
            voice_hosted_reduce_command,
            voice_turn_end_command,
            read_image_texts_command,
            ask_image_support_command,
            ask_think_levels_command,
            start_region_capture_command,
            complete_region_capture_command,
            cancel_region_capture_command,
            take_pending_screenshot_command,
            pin_picker_command,
            publish_island_snapshot_command,
            island_set_hover_command,
            island_place_chip_command,
            island_follow_drag_command,
            island_restore_command,
            island_pin_command,
            island_open_session_command,
            current_island_shot_command,
            island_shot_preview_command,
            island_clear_shot_command,
            island_forget_shot_command,
            island_send_text_command,
            island_claim_keyboard_command,
            island_set_reading_command,
            island_set_content_height_command,
            island_set_hide_when_idle_command,
            island_hide_when_idle_command,
            island_set_enabled_command,
            island_enabled_command,
            current_island_view_command,
            get_app_locale_command,
            set_app_locale_command,
            load_chat_store_command,
            list_chat_store_command,
            load_chat_session_command,
            search_chat_store_command,
            list_import_sessions_command,
            import_session_command,
            save_chat_store_command,
            save_pasted_image_command,
            save_pasted_text_command,
            read_pasted_text_command,
            clipboard_file_paths_command,
            existing_local_paths_command,
            resolve_chat_image_command,
            reveal_chat_file_command,
            open_chat_file_command,
            copy_chat_file_command,
            notify_chat_done_command,
            frontend_release_status_command,
            frontend_release_rollback_lkg_command,
            frontend_release_use_bundled_command,
            frontend_release_publish_command,
            l1_reload_now_command,
            quit_prompt_pending_command,
            dismiss_quit_prompt_command,
            confirm_app_quit_command,
            channel_link::teamups_channel_connected_command,
            channel_link::teamups_channel_pref_command,
            channel_link::teamups_channel_set_enabled_command,
            channel_link::teamups_channel_set_node_enabled_command,
            channel_link::teamups_channel_set_node_relax_command,
            channel_link::teamups_channel_set_transcript_enabled_command,
            channel_link::teamups_channel_transcript_command,
            channel_link::teamups_channel_since_command,
            channel_link::teamups_channel_ask_command,
            channel_link::teamups_channel_reply_command,
            channel_link::teamups_channel_chats_command,
            channel_link::teamups_channel_inventory_command,
            channel_link::teamups_channel_image_command,
            channel_link::teamups_channel_note_command,
            dock::dock_toggle_command,
            dock::dock_toggle_main_command,
            dock_main_autofold::dock_set_main_autofold_hold_command,
            dock_anchor::dock_toolbox_overlay_ready,
            dock_anchor::dock_toolbox_snapshot_result,
            dock_anchor::dock_toolbox_overlay_done,
            commands::dock_preflight_command,
            commands::dock_open_repair_preview_command,
            dock::dock_companion_state_command,
            dock::dock_open_ask_command,
            dock_context::capture_frontmost_context_command,
            dock_context::dock_ask_with_context_command,
            dock_context::dock_drop_files_command,
            dock_context::take_pending_dock_prefill_command,
            dock::dock_resize_command,
            dock::dock_snap_edge_command,
            dock_drag::dock_drag_begin_command,
            dock_drag::dock_drag_move_command,
            dock_drag::dock_drag_end_command,
            dock_drag::dock_drag_cancel_command,
            desktop_context_get_status_command,
            desktop_context_set_enabled_command,
            desktop_context_set_paused_command,
            desktop_context_set_retention_command,
            desktop_context_set_allow_visual_command,
            desktop_context_set_exclude_apps_command,
            desktop_context_clear_history_command,
            dock::mark_first_run_done_command
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(startup::handle_run_event);
}
