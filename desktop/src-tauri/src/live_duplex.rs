//! Desktop controller for full-duplex live sessions.
//!
//! Owns at most one active `LiveSession` + `DuplexAudio` engine at a time,
//! prevents microphone contention with `voice_ptt`, and broadcasts
//! `live-duplex-state` snapshots to both the Ask window and the Island.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use agent_doctor_live::{
    live_key_status, load_live_api_key, load_live_prefs, official_live_enabled, save_live_api_key,
    save_live_prefs, teamups_live_auth, DoubaoConfig, DoubaoRealtimeAdapter, GeminiConfig,
    GeminiDuplexAdapter, LiveAdapter, LiveClientEvent, LiveEffect, LivePhase, LivePrefs,
    LiveRegion, LiveServerEvent, LiveSession, LiveSnapshot, LiveTask, LiveTaskState,
    LoopbackAdapter, TeamupsLiveAdapter, TeamupsLiveConfig, TeamupsLiveMode, VENDOR_DOUBAO,
    VENDOR_GEMINI,
};
use agent_doctor_voice::{
    start_duplex_audio, synth_test_tone_pcm16, DuplexConfig, SpeechErrorCode, DUPLEX_FRAME_BYTES,
    DUPLEX_FRAME_MS,
};
use tauri::{AppHandle, Emitter};

use crate::live_tasks::TaskReply;

enum ControlCmd {
    SetMuted(bool),
    TestAec,
    ToolDone {
        call_id: String,
        reply: TaskReply,
    },
    Task(LiveTask),
    SpeakText(String),
    Notice {
        pcm16: Vec<u8>,
        sample_rate: u32,
        text: String,
    },
    Stop,
}

/// Short enough that the server still gets audio at the pace of real time.
const MIC_GAP: Duration = Duration::from_millis(200);
/// The audio engine restarts itself when a headset comes or goes. Past this,
/// there is no microphone to restart on.
const MIC_GONE: Duration = Duration::from_secs(15);
const ERR_MIC_LOST: &str = "mic_lost";
const ERR_MIC_DENIED: &str = "mic_denied";
const ERR_MIC_START: &str = "mic_start_failed";

static CONTROL: OnceLock<Mutex<Option<Sender<ControlCmd>>>> = OnceLock::new();
/// Bumped by every start and stop, so a slow connect notices it was cancelled.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static SNAPSHOT: OnceLock<Mutex<LiveSnapshot>> = OnceLock::new();

/// The job outlives the call, so the next call can show it and wait for it.
static TASK: Mutex<Option<LiveTask>> = Mutex::new(None);

fn control_lock() -> &'static Mutex<Option<Sender<ControlCmd>>> {
    CONTROL.get_or_init(|| Mutex::new(None))
}

fn snapshot_lock() -> &'static Mutex<LiveSnapshot> {
    SNAPSHOT.get_or_init(|| Mutex::new(LiveSnapshot::default()))
}

pub fn current_state() -> LiveSnapshot {
    snapshot_lock()
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

pub fn is_active() -> bool {
    current_state().active
}

fn publish(app: &AppHandle, snap: LiveSnapshot) {
    if let Ok(mut guard) = snapshot_lock().lock() {
        *guard = snap.clone();
    }
    let _ = app.emit("live-duplex-state", &snap);
}

/// Publishes only while `generation` still owns the session. The check happens
/// under the snapshot lock, so an ending session cannot overwrite a newer one.
fn publish_from(app: &AppHandle, generation: u64, snap: LiveSnapshot) {
    let Ok(mut guard) = snapshot_lock().lock() else {
        return;
    };
    if GENERATION.load(Ordering::SeqCst) != generation {
        return;
    }
    *guard = snap.clone();
    let _ = app.emit("live-duplex-state", &snap);
}

pub fn get_prefs() -> LivePrefs {
    load_live_prefs()
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveDuplexAccess {
    pub doubao: bool,
    pub qwen: bool,
    pub gemini: bool,
    pub openai: bool,
    pub official: bool,
}

pub fn key_status() -> LiveDuplexAccess {
    let keys = live_key_status();
    LiveDuplexAccess {
        doubao: keys.doubao,
        qwen: keys.qwen,
        gemini: keys.gemini,
        openai: keys.openai,
        official: official_live_enabled(),
    }
}

pub fn save_key(app: &AppHandle, vendor: &str, api_key: &str) -> Result<LiveDuplexAccess, String> {
    save_live_api_key(vendor, api_key).map_err(|err| err.to_string())?;
    let snap = current_state();
    if !snap.active && !snap.error.is_empty() {
        // The last failure was about the previous key.
        publish(
            app,
            LiveSnapshot {
                region: snap.region,
                ..Default::default()
            },
        );
    }
    Ok(key_status())
}

pub fn set_prefs(app: &AppHandle, prefs: LivePrefs) -> Result<LivePrefs, String> {
    let saved = save_live_prefs(&prefs).map_err(|err| err.to_string())?;
    if !saved.enabled && is_active() {
        stop(app);
    } else if !is_active() {
        let snap = LiveSnapshot {
            region: saved.region,
            ..Default::default()
        };
        publish(app, snap);
    }
    Ok(saved)
}

pub fn start(
    app: &AppHandle,
    region_override: Option<String>,
    direct_to_agent: bool,
) -> Result<LiveSnapshot, String> {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let prefs = load_live_prefs();
    let region = region_override
        .as_deref()
        .and_then(LiveRegion::parse)
        .unwrap_or(prefs.region);
    let connecting = LiveSnapshot {
        active: true,
        phase: LivePhase::Connecting,
        region,
        ..Default::default()
    };
    publish(app, connecting.clone());

    let app_handle = app.clone();
    thread::Builder::new()
        .name("live-duplex-open".into())
        .spawn(move || {
            // Stop any previous live session or PTT capture first so the mic is free.
            if let Ok(mut guard) = control_lock().lock() {
                if let Some(tx) = guard.take() {
                    let _ = tx.send(ControlCmd::Stop);
                    drop(guard);
                    thread::sleep(Duration::from_millis(60));
                }
            }
            if crate::voice_ptt::is_active() {
                crate::voice_ptt::cancel();
                thread::sleep(Duration::from_millis(80));
            }
            if GENERATION.load(Ordering::SeqCst) != generation {
                return;
            }
            if let Err(err) = open(&app_handle, generation, region, prefs, direct_to_agent) {
                publish_from(
                    &app_handle,
                    generation,
                    LiveSnapshot {
                        phase: LivePhase::Error,
                        region,
                        error: err,
                        ..Default::default()
                    },
                );
            }
        })
        .map_err(|err| format!("failed to spawn live open thread: {err}"))?;

    Ok(connecting)
}

fn open(
    app: &AppHandle,
    generation: u64,
    region: LiveRegion,
    prefs: LivePrefs,
    direct_to_agent: bool,
) -> Result<LiveSnapshot, String> {
    let audio = start_duplex_audio(DuplexConfig {
        aec_enabled: prefs.aec_enabled,
        ..Default::default()
    })
    .map_err(|err| {
        eprintln!("[live-duplex] microphone start failed: {}", err.detail);
        match err.code {
            SpeechErrorCode::PermissionDenied => ERR_MIC_DENIED.to_string(),
            _ => ERR_MIC_START.to_string(),
        }
    })?;

    let aec_active = audio.aec_active();
    // The official tab uses the relay. Domestic and overseas stay on the
    // user's own keys. The relay currently accepts domestic starts only.
    let mut adapter: Box<dyn LiveAdapter> = match region {
        LiveRegion::Official => {
            if !official_live_enabled() {
                audio.stop();
                return Err("live_disabled".into());
            }
            let (url, license) = teamups_live_auth()
                .ok()
                .flatten()
                .ok_or_else(|| "live_unauthorized".to_string())?;
            Box::new(TeamupsLiveAdapter::new(TeamupsLiveConfig {
                url,
                license,
                region: LiveRegion::Domestic,
                mode: if direct_to_agent {
                    TeamupsLiveMode::Agent
                } else {
                    TeamupsLiveMode::Task
                },
                aec: prefs.aec_enabled,
                session_id: None,
            }))
        }
        LiveRegion::Domestic => {
            if let Some(key) = load_live_api_key(VENDOR_DOUBAO) {
                if direct_to_agent {
                    Box::new(DoubaoRealtimeAdapter::for_agent(key))
                } else {
                    Box::new(DoubaoRealtimeAdapter::new(
                        DoubaoConfig::new(key).with_task_tools(),
                    ))
                }
            } else if direct_to_agent {
                audio.stop();
                return Err(agent_doctor_live::doubao::ERR_KEY.into());
            } else {
                Box::new(LoopbackAdapter::new(region))
            }
        }
        LiveRegion::Overseas => {
            if let Some(key) = load_live_api_key(VENDOR_GEMINI) {
                if direct_to_agent {
                    Box::new(GeminiDuplexAdapter::for_agent(key, aec_active))
                } else {
                    Box::new(GeminiDuplexAdapter::new(
                        GeminiConfig::new(key, aec_active).with_task_tools(),
                    ))
                }
            } else if direct_to_agent {
                audio.stop();
                return Err(agent_doctor_live::gemini::ERR_KEY.into());
            } else {
                Box::new(LoopbackAdapter::new(region))
            }
        }
    };
    if let Err(err) = adapter.connect() {
        audio.stop();
        return Err(err.to_string());
    }
    let (ctrl_tx, ctrl_rx) = mpsc::channel::<ControlCmd>();
    let tool_tx = ctrl_tx.clone();
    // `stop` bumps the generation before it takes this lock, so it either
    // cancels us here or finds the channel it needs.
    let owned = match control_lock().lock() {
        Ok(mut guard) if GENERATION.load(Ordering::SeqCst) == generation => {
            *guard = Some(ctrl_tx);
            true
        }
        _ => false,
    };
    if !owned {
        // The user pressed End while we were still connecting.
        let _ = adapter.send(LiveClientEvent::Close);
        audio.stop();
        return Ok(current_state());
    }

    let mut session = LiveSession::new(region, adapter.id(), aec_active)
        .with_model_led_turns(adapter.model_led_turns())
        .with_metered(adapter.metered())
        .with_direct_handoff(direct_to_agent)
        .with_idle_timeout_secs(prefs.idle_timeout_secs);
    // The session loop must handle even the first batch: it may contain work.
    if let Some(task) = open_task() {
        session.set_task(task);
    }

    let initial = session.snapshot();
    publish_from(app, generation, initial.clone());

    let app_handle = app.clone();
    thread::Builder::new()
        .name("live-duplex-session".into())
        .spawn(move || {
            let mut last_emit = Instant::now();
            let mut last_phase = session.phase();
            let mut last_elapsed = 0u64;
            let mut last_barge = 0u64;
            let mut last_muted = false;
            let mut last_task = session.snapshot().task;
            let apply_effects =
                |effects: &[LiveEffect],
                 adapter: &mut dyn LiveAdapter,
                 audio: &agent_doctor_voice::DuplexAudio| {
                    apply_effects(effects, adapter, audio, &app_handle, &tool_tx);
                };

            // Recorded while we were still dialing. Sent now it would be a burst.
            while audio.rx.try_recv().is_ok() {}
            let mut last_mic = Instant::now();
            let mut covered = Instant::now();
            let agent_voice =
                adapter.id() == "gemini-live-agent" || adapter.id() == "doubao-live-agent";
            let mut ack_watch: Option<(Instant, String)> = None;
            let mut speak_fallback: Option<(Instant, String)> = None;
            let mut reply_before_turn = String::new();
            let mut heard_user = String::new();
            let screen_stream_allowed = adapter.id() != "local-loopback";
            let mut last_screen_poll = Instant::now() - Duration::from_secs(1);
            let mut last_screen_seq = 0u64;

            while session.is_active() {
                while let Ok(cmd) = ctrl_rx.try_recv() {
                    match cmd {
                        ControlCmd::SetMuted(muted) => {
                            let effects = session.set_muted(muted);
                            apply_effects(&effects, adapter.as_mut(), &audio);
                        }
                        ControlCmd::TestAec => {
                            let tone = synth_test_tone_pcm16(440.0, 1800, 16_000);
                            adapter.queue_test_playback(tone, 16_000);
                        }
                        ControlCmd::ToolDone { call_id, reply } => {
                            let effects =
                                session.on_tool_finished(call_id, reply.output, reply.is_error);
                            apply_effects(&effects, adapter.as_mut(), &audio);
                        }
                        ControlCmd::Task(task) => session.set_task(task),
                        ControlCmd::SpeakText(text) => {
                            let effects = session.speak_via_model(text.clone());
                            apply_effects(&effects, adapter.as_mut(), &audio);
                            speak_fallback = Some((Instant::now(), text));
                        }
                        ControlCmd::Notice {
                            pcm16,
                            sample_rate,
                            text,
                        } => {
                            session.queue_spoken_notice(pcm16, sample_rate, text);
                        }
                        ControlCmd::Stop => {
                            let effects = session.stop();
                            apply_effects(&effects, adapter.as_mut(), &audio);
                        }
                    }
                }
                if !session.is_active() {
                    break;
                }

                for event in adapter.poll() {
                    if agent_voice {
                        if let LiveServerEvent::UserTranscript { text, .. } = &event {
                            let text = text.trim();
                            if !text.is_empty()
                                && (heard_user.is_empty() || !text.starts_with(&heard_user))
                            {
                                reply_before_turn = session.snapshot().assistant_transcript;
                            }
                            if !text.is_empty() {
                                heard_user = text.to_string();
                            }
                        }
                        if let LiveServerEvent::ToolCall { name, .. } = &event {
                            if name == agent_doctor_live::tasks::TOOL_START
                                || name == agent_doctor_live::tasks::TOOL_SPEAK
                            {
                                let snap = session.snapshot();
                                let already_replied = snap.phase == LivePhase::Speaking
                                    || (!snap.assistant_transcript.is_empty()
                                        && snap.assistant_transcript != reply_before_turn);
                                ack_watch = if already_replied {
                                    None
                                } else {
                                    Some((Instant::now(), reply_before_turn.clone()))
                                };
                            }
                        }
                    }
                    let effects = session.on_server_event(event);
                    apply_effects(&effects, adapter.as_mut(), &audio);
                }
                let handoff = session.poll_direct_handoff();
                apply_effects(&handoff, adapter.as_mut(), &audio);
                if !session.is_active() {
                    break;
                }
                if let Some((since, prior)) = ack_watch.clone() {
                    let snap = session.snapshot();
                    let replied = snap.phase == LivePhase::Speaking
                        || (!snap.assistant_transcript.is_empty()
                            && snap.assistant_transcript != prior);
                    if replied || snap.phase == LivePhase::Interrupted {
                        ack_watch = None;
                    } else if since.elapsed() >= Duration::from_millis(1600)
                        && snap.phase == LivePhase::Listening
                        && !snap.muted
                    {
                        ack_watch = None;
                        speak_live_notice(fallback_ack(&snap.user_transcript));
                    }
                }

                if let Some((since, pending_text)) = speak_fallback.clone() {
                    let snap = session.snapshot();
                    if snap.phase == LivePhase::Speaking || snap.phase == LivePhase::Interrupted {
                        speak_fallback = None;
                    } else if since.elapsed() >= Duration::from_millis(1800) {
                        speak_fallback = None;
                        eprintln!(
                            "[live-duplex] native speak stayed silent, falling back to local TTS"
                        );
                        speak_local_notice(pending_text);
                    }
                }

                let aec_now = audio.aec_active();
                session.set_aec_active(aec_now);
                adapter.set_aec_active(aec_now);
                match audio.rx.recv_timeout(Duration::from_millis(30)) {
                    Ok(frame) => {
                        last_mic = Instant::now();
                        covered = last_mic;
                        let effects =
                            session.on_audio_frame(frame.pcm16_16k, frame.rms, frame.duration_ms);
                        apply_effects(&effects, adapter.as_mut(), &audio);
                    }
                    Err(RecvTimeoutError::Timeout) if last_mic.elapsed() >= MIC_GONE => {
                        let effects = session.on_server_event(LiveServerEvent::Error {
                            message: ERR_MIC_LOST.into(),
                            recoverable: false,
                        });
                        apply_effects(&effects, adapter.as_mut(), &audio);
                    }
                    Err(RecvTimeoutError::Timeout) if covered.elapsed() >= MIC_GAP => {
                        // Silence keeps the server and our own clocks going.
                        let frames = covered.elapsed().as_millis() as u64 / DUPLEX_FRAME_MS;
                        covered = Instant::now();
                        for _ in 0..frames {
                            let silence = vec![0; DUPLEX_FRAME_BYTES];
                            let effects = session.on_audio_frame(silence, 0.0, DUPLEX_FRAME_MS);
                            apply_effects(&effects, adapter.as_mut(), &audio);
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => {
                        let effects = session.stop();
                        apply_effects(&effects, adapter.as_mut(), &audio);
                        break;
                    }
                }

                let snap = session.snapshot();
                let barged = snap.barge_count != last_barge;
                if barged {
                    // User spoke over the assistant: immediately cancel any queued or
                    // multi-step desktop action (screen_batch / drag / type) before
                    // waiting for the voice model to emit a tool stop.
                    agent_doctor_computer::bump_action_generation();
                    if screen_stream_allowed {
                        agent_doctor_computer::warm_watch("");
                        if let Some((seq, jpeg, width, height)) =
                            agent_doctor_computer::latest_watch_jpeg(last_screen_seq, 768)
                        {
                            last_screen_seq = seq;
                            let effects = session.on_screen_frame(jpeg, width, height, seq);
                            apply_effects(&effects, adapter.as_mut(), &audio);
                        }
                    }
                }
                if screen_stream_allowed
                    && last_screen_poll.elapsed() >= Duration::from_millis(350)
                    && matches!(
                        snap.phase,
                        LivePhase::Listening | LivePhase::Speaking | LivePhase::Interrupted
                    )
                {
                    last_screen_poll = Instant::now();
                    agent_doctor_computer::warm_watch("");
                    if let Some((seq, jpeg, width, height)) =
                        agent_doctor_computer::latest_watch_jpeg(last_screen_seq, 768)
                    {
                        last_screen_seq = seq;
                        let effects = session.on_screen_frame(jpeg, width, height, seq);
                        apply_effects(&effects, adapter.as_mut(), &audio);
                    }
                }
                let changed = snap.phase != last_phase
                    || snap.elapsed_secs != last_elapsed
                    || barged
                    || snap.muted != last_muted
                    || snap.task != last_task;
                if changed || last_emit.elapsed() >= Duration::from_millis(160) {
                    last_phase = snap.phase;
                    last_elapsed = snap.elapsed_secs;
                    last_barge = snap.barge_count;
                    last_muted = snap.muted;
                    last_task = snap.task.clone();
                    last_emit = Instant::now();
                    publish_from(&app_handle, generation, snap);
                }
            }

            audio.stop();
            if let Ok(mut guard) = control_lock().lock() {
                if GENERATION.load(Ordering::SeqCst) == generation {
                    *guard = None;
                }
            }
            let mut final_snap = session.snapshot();
            final_snap.active = false;
            if final_snap.phase != LivePhase::Error {
                final_snap.phase = LivePhase::Off;
            }
            final_snap.mic_rms = 0.0;
            publish_from(&app_handle, generation, final_snap);
        })
        .map_err(|err| format!("failed to start live session thread: {err}"))?;

    Ok(initial)
}

fn apply_effects(
    effects: &[LiveEffect],
    adapter: &mut dyn LiveAdapter,
    audio: &agent_doctor_voice::DuplexAudio,
    app: &AppHandle,
    replies: &Sender<ControlCmd>,
) {
    for effect in effects {
        match effect {
            LiveEffect::SendClient(event) => {
                let _ = adapter.send(event.clone());
            }
            LiveEffect::PlayAudio { pcm16, sample_rate } => {
                let _ = audio.play_pcm16(pcm16.clone(), *sample_rate);
            }
            LiveEffect::FlushPlayback => {
                audio.flush_playback();
            }
            LiveEffect::RunTool {
                call_id,
                name,
                arguments,
            } => {
                let app = app.clone();
                let replies = replies.clone();
                let (call_id, name) = (call_id.clone(), name.clone());
                let request = agent_doctor_live::tasks::request_text(arguments);
                let continue_current = name == agent_doctor_live::tasks::TOOL_START
                    && agent_doctor_live::tasks::continue_current(arguments);
                let generation = GENERATION.load(Ordering::SeqCst);
                if name == agent_doctor_live::tasks::TOOL_STOP {
                    agent_doctor_computer::bump_action_generation();
                    crate::computer_esc_stop::stop_computer_runs();
                } else if name == agent_doctor_live::tasks::TOOL_CHANGE {
                    agent_doctor_computer::bump_action_generation();
                }
                eprintln!("[live-duplex] dispatch: {} {name}", adapter.id());
                // The Ask window answers in its own time. The talk goes on.
                let _ = thread::Builder::new()
                    .name("live-task-call".into())
                    .spawn(move || {
                        if GENERATION.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        let reply = crate::live_tasks::ask_window_with_continuation(
                            &app,
                            &name,
                            &request,
                            continue_current,
                        );
                        let result = serde_json::from_str::<serde_json::Value>(&reply.output).ok();
                        let status = result
                            .as_ref()
                            .and_then(|value| value["status"].as_str())
                            .unwrap_or("reply");
                        eprintln!(
                            "[live-duplex] {name} status={status} err={}",
                            reply.is_error
                        );
                        if (name == agent_doctor_live::tasks::TOOL_START
                            || name == agent_doctor_live::tasks::TOOL_SPEAK)
                            && GENERATION.load(Ordering::SeqCst) == generation
                        {
                            if let Some(speech) = direct_progress_speech(
                                &name,
                                result.as_ref(),
                                reply.is_error,
                                &request,
                            ) {
                                // Direct mode drops local tool results, and a status check is not a failed delivery.
                                speak_live_notice(speech);
                            } else {
                                let _ = app.emit("live-task-delivery", status);
                            }
                        }
                        let _ = replies.send(ControlCmd::ToolDone { call_id, reply });
                    });
            }
            LiveEffect::CloseSession { .. } => {}
        }
    }
}

/// The spoken answer when a direct voice turn only asked about the running job.
fn direct_progress_speech(
    name: &str,
    result: Option<&serde_json::Value>,
    is_error: bool,
    request: &str,
) -> Option<String> {
    if name != agent_doctor_live::tasks::TOOL_SPEAK || is_error {
        return None;
    }
    let jobs = result?.get("jobs")?.as_array()?;
    let chinese = request
        .chars()
        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch));
    let active = jobs
        .iter()
        .rev()
        .find(|job| matches!(job["state"].as_str(), Some("running" | "needs_you")));
    if active.is_some_and(|job| job["state"] == "needs_you") {
        return Some(if chinese {
            "有一步要你在对话里点一下确认，才能继续。".into()
        } else {
            "The task needs your confirmation in the chat to continue.".into()
        });
    }
    let detail = active.and_then(|job| {
        [&job["current_step"], &job["latest"]]
            .into_iter()
            .filter_map(|value| value.as_str())
            .map(str::trim)
            .find(|value| !value.is_empty())
    });
    Some(match (chinese, detail) {
        (true, Some(detail)) => format!("任务还在进行中。{detail}"),
        (false, Some(detail)) => format!("The task is still running. {detail}"),
        (true, None) => "任务还在进行中。".into(),
        (false, None) => "The task is still running.".into(),
    })
}

fn send_control(cmd: ControlCmd) {
    if let Ok(guard) = control_lock().lock() {
        if let Some(tx) = guard.as_ref() {
            let _ = tx.send(cmd);
        }
    }
}

fn open_task() -> Option<LiveTask> {
    let task = TASK.lock().ok()?.clone()?;
    task.state.is_open().then_some(task)
}

/// The Ask window reports where the job stands, and what to say about it.
pub fn report_task(state: LiveTaskState, text: String, speech: String) {
    let task = LiveTask { state, text };
    if let Ok(mut guard) = TASK.lock() {
        *guard = Some(task.clone());
    }
    send_control(ControlCmd::Task(task));
    speak_live_notice(speech);
}

fn fallback_ack(user_text: &str) -> String {
    if user_text
        .chars()
        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
    {
        "好的。".into()
    } else {
        "Okay.".into()
    }
}

fn speak_live_notice(speech: String) {
    let speech = speech.trim().to_string();
    let snap = current_state();
    if speech.is_empty() || !snap.active {
        return;
    }
    if snap.adapter == "loopback" {
        speak_local_notice(speech);
        return;
    }
    match snap.region {
        LiveRegion::Domestic | LiveRegion::Official => {
            send_control(ControlCmd::SpeakText(speech));
        }
        LiveRegion::Overseas => {
            let _ = thread::Builder::new()
                .name("live-task-speech".into())
                .spawn(move || {
                    let synthesized = load_live_api_key(VENDOR_GEMINI)
                        .filter(|key| !key.trim().is_empty())
                        .and_then(|key| {
                            match agent_doctor_live::gemini::synthesize_tts(
                                &key,
                                &speech,
                                agent_doctor_live::gemini::GEMINI_VOICE,
                            ) {
                                Ok(audio) => Some(audio),
                                Err(err) => {
                                    eprintln!(
                                        "[live-tasks] gemini tts failed, falling back: {err}"
                                    );
                                    None
                                }
                            }
                        });
                    if let Some((pcm16, sample_rate)) = synthesized.or_else(|| {
                        crate::live_tasks::synthesize(&speech)
                            .map_err(|err| eprintln!("[live-tasks] could not speak: {err}"))
                            .ok()
                    }) {
                        send_control(ControlCmd::Notice {
                            pcm16,
                            sample_rate,
                            text: speech,
                        });
                    }
                });
        }
    }
}

fn speak_local_notice(speech: String) {
    let speech = speech.trim().to_string();
    if speech.is_empty() || !is_active() {
        return;
    }
    let _ = thread::Builder::new()
        .name("live-task-speech".into())
        .spawn(move || match crate::live_tasks::synthesize(&speech) {
            Ok((pcm16, sample_rate)) => send_control(ControlCmd::Notice {
                pcm16,
                sample_rate,
                text: speech,
            }),
            Err(err) => eprintln!("[live-tasks] could not speak: {err}"),
        });
}

pub fn set_muted(muted: bool) -> LiveSnapshot {
    if let Ok(guard) = control_lock().lock() {
        if let Some(tx) = guard.as_ref() {
            let _ = tx.send(ControlCmd::SetMuted(muted));
        }
    }
    current_state()
}

pub fn test_aec() -> Result<LiveSnapshot, String> {
    if let Ok(guard) = control_lock().lock() {
        if let Some(tx) = guard.as_ref() {
            tx.send(ControlCmd::TestAec)
                .map_err(|_| "live session is not running".to_string())?;
            return Ok(current_state());
        }
    }
    Err("live session is not running".to_string())
}

pub fn stop(app: &AppHandle) -> LiveSnapshot {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut guard) = control_lock().lock() {
        if let Some(tx) = guard.take() {
            let _ = tx.send(ControlCmd::Stop);
        }
    }
    let mut snap = current_state();
    snap.active = false;
    snap.phase = LivePhase::Off;
    snap.mic_rms = 0.0;
    publish(app, snap.clone());
    snap
}

#[cfg(test)]
mod progress_check_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn direct_progress_checks_have_a_spoken_answer() {
        let result = json!({"jobs": [
            {"state": "done", "result": "旧结果"},
            {"state": "running", "current_step": "正在打开计算器。"}
        ]});
        assert_eq!(
            direct_progress_speech("speak_task", Some(&result), false, "好了吗").as_deref(),
            Some("任务还在进行中。正在打开计算器。")
        );
        let unchanged = json!({"status": "unchanged", "jobs": [{"state": "running"}]});
        assert_eq!(
            direct_progress_speech("speak_task", Some(&unchanged), false, "is it done?").as_deref(),
            Some("The task is still running.")
        );
        let started = json!({"status": "started"});
        assert_eq!(
            direct_progress_speech("speak_task", Some(&started), false, "好了吗"),
            None
        );
        assert_eq!(
            direct_progress_speech("change_task", Some(&result), false, "好了吗"),
            None
        );
        assert_eq!(
            direct_progress_speech("speak_task", Some(&result), true, "好了吗"),
            None
        );
    }
}
