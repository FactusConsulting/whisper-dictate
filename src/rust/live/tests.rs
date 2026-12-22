use std::cell::RefCell;

use base64::{engine::general_purpose::STANDARD, Engine};

use super::*;

#[test]
fn mixed_language_hints_and_auto_detection_are_distinct() {
    let update = session_update(
        Some("da, en"),
        Some("Technical Danish".into()),
        vec!["Øresund".into()],
    );
    let input = &update["session"]["audio"]["input"];
    assert_eq!(input.get("turn_detection"), Some(&Value::Null));
    assert_eq!(input["format"], json!({"type":"audio/pcm", "rate":24000}));
    assert_eq!(
        input["transcription"],
        json!({
            "model": "gpt-live-transcribe", "languages": ["da", "en"],
            "prompt": "Technical Danish", "keywords": ["Øresund"]
        })
    );
    let auto = session_update(Some(" "), None, vec![]);
    assert_eq!(
        auto["session"]["audio"]["input"]["transcription"],
        json!({"model": "gpt-live-transcribe"})
    );
}

fn decode(encoded: &str) -> Vec<i16> {
    STANDARD
        .decode(encoded)
        .unwrap()
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(i16::from_le_bytes)
        .collect()
}

#[test]
fn pcm_interpolation_spans_odd_chunks_and_flushes_the_fractional_tail() {
    let source = [-1.0, 0.5, -1.0, 0.5];
    for split in 0..=source.len() {
        let mut encoder = pcm::Encoder::default();
        let samples: Vec<_> = [
            encoder.encode(&source[..split], false),
            encoder.encode(&source[split..], true),
        ]
        .into_iter()
        .flatten()
        .flat_map(|data| decode(&data))
        .collect();
        assert_eq!(samples, [-32767, 0, 0, -32767, 0, 16384]);
    }
}

fn session() -> (LiveSession, mpsc::SyncSender<Result<String>>) {
    let (tx, result) = mpsc::sync_channel(1);
    let session = LiveSession {
        shared: Arc::default(),
        result,
        timeout: Duration::from_secs(1),
    };
    (session, tx)
}

#[test]
fn release_appends_tail_before_commit_and_never_uses_deltas_as_final_text() {
    let (session, _tx) = session();
    let mut stream = Stream::default();
    let previews = RefCell::new(Vec::new());
    let preview = |text| previews.borrow_mut().push(text);
    let mut outgoing = Vec::new();
    let mut send = |event| {
        outgoing.push(event);
        Ok(())
    };
    session.push(&[0.0, 0.0]);
    stream
        .on_event(json!({"type":"session.updated"}), &preview)
        .unwrap();
    stream.flush(&session.shared, &mut send).unwrap();
    for delta in ["Hej", " verden"] {
        let event = json!({
            "type":"conversation.item.input_audio_transcription.delta", "delta":delta
        });
        assert_eq!(stream.on_event(event, &preview).unwrap(), None);
    }
    session.push(&[1.0, 1.0]);
    session.shared.pending.lock().unwrap().released = true;
    stream.flush(&session.shared, &mut send).unwrap();
    assert_eq!(outgoing.len(), 3);
    assert_eq!(outgoing[0]["type"], "input_audio_buffer.append");
    assert_eq!(outgoing[1]["type"], "input_audio_buffer.append");
    assert_eq!(
        decode(outgoing[1]["audio"].as_str().unwrap()),
        [10922, 32767, 32767, 32767]
    );
    assert_eq!(outgoing[2]["type"], "input_audio_buffer.commit");
    let late = json!({"type":"conversation.item.input_audio_transcription.delta", "delta":"!"});
    stream.on_event(late, &preview).unwrap();
    assert_eq!(*previews.borrow(), ["Hej", "Hej verden"]);
    let done = json!({
        "type":"conversation.item.input_audio_transcription.completed", "transcript":"Hej, verden!"
    });
    assert_eq!(
        stream.on_event(done, &preview).unwrap().as_deref(),
        Some("Hej, verden!")
    );
}

#[test]
fn cancellation_and_overflow_never_commit_a_partial_recording() {
    let (live, _tx) = session();
    live.push(&[0.5]);
    let shared = Arc::clone(&live.shared);
    drop(live);
    let mut stream = Stream::default();
    assert!(stream
        .flush(&shared, |_| panic!("sent after cancel"))
        .is_err());

    let (live, _tx) = session();
    live.push(&vec![0.1; BACKLOG_SAMPLES]);
    live.push(&[0.2]);
    assert!(stream
        .flush(&live.shared, |_| panic!("sent partial audio"))
        .is_err());
    assert!(live.finish().unwrap_err().to_string().contains("overflow"));
}

#[test]
fn runtime_stop_or_expired_deadline_rejects_even_a_buffered_result() {
    let (live, tx) = session();
    let live = live.with_runtime_activity(Arc::new(AtomicBool::new(false)));
    tx.send(Ok("too late".into())).unwrap();
    assert!(live.finish().unwrap_err().to_string().contains("cancelled"));

    let (mut live, tx) = session();
    live.timeout = Duration::ZERO;
    tx.send(Ok("too late".into())).unwrap();
    assert!(live.finish().unwrap_err().to_string().contains("timed out"));
}

fn record(preview: Preview) -> LiveSession {
    LiveSession::start("local-test".into(), 5000, None, None, vec![], preview).unwrap()
}

#[test]
fn a_long_unicode_preview_is_bounded_and_runtime_stop_never_commits_it() {
    realtime::loopback::with_peer(|peer| {
        let active = Arc::new(AtomicBool::new(true));
        let (tx, preview) = mpsc::channel();
        let live = record(Arc::new(move |text| tx.send(text).unwrap()))
            .with_runtime_activity(Arc::clone(&active));
        assert_eq!(peer.receive()["type"], "session.update");
        peer.send(json!({"type":"session.updated"}));
        live.push(&[0.5]);
        assert_eq!(peer.receive()["type"], "input_audio_buffer.append");
        let suffix = "Ø".repeat(crate::dictate::session::PREVIEW_TEXT_CHARS);
        peer.send(json!({
            "type":"conversation.item.input_audio_transcription.delta",
            "delta":format!("old{suffix}")
        }));
        assert_eq!(
            preview.recv_timeout(Duration::from_secs(5)).unwrap(),
            suffix
        );
        active.store(false, Ordering::Release);
        peer.expect_disconnect();
        assert!(live.finish().unwrap_err().to_string().contains("cancelled"));
    });
}

#[test]
fn early_completion_does_not_inject_a_transcript_for_uncommitted_audio() {
    realtime::loopback::with_peer(|peer| {
        let live = record(Arc::new(drop));
        live.push(&[0.5]);
        assert_eq!(peer.receive()["type"], "session.update");
        peer.send(json!({
            "type":"conversation.item.input_audio_transcription.completed",
            "transcript":"unrelated"
        }));
        assert!(live
            .finish()
            .unwrap_err()
            .to_string()
            .contains("early transcript"));
        peer.expect_disconnect();
    });
}

#[test]
fn release_deadline_stops_a_stalled_setup_without_sending_recorded_audio() {
    realtime::loopback::with_peer(|peer| {
        let mut live = record(Arc::new(drop));
        live.push(&[0.5]);
        assert_eq!(peer.receive()["type"], "session.update");
        live.timeout = STOP_POLL * 2;
        assert!(live.finish().unwrap_err().to_string().contains("timed out"));
        peer.expect_disconnect();
    });
}

#[test]
fn a_worker_exit_is_distinct_from_a_network_timeout() {
    let (live, tx) = session();
    drop(tx);
    assert!(live
        .finish()
        .unwrap_err()
        .to_string()
        .contains("worker exited"));
}

#[test]
fn failed_or_incomplete_events_cannot_promote_preview_text() {
    let mut stream = Stream {
        phase: Phase::Committed,
        partial: "provisional".into(),
        ..Stream::default()
    };
    for suffix in ["failed", "completed"] {
        let kind = format!("conversation.item.input_audio_transcription.{suffix}");
        assert!(stream.on_event(json!({"type":kind}), &drop).is_err());
    }
}
