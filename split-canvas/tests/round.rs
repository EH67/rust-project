use split_canvas_phase1_prototype::{
    protocol::{Color, Half, Phase, Point, ServerMessage, Stroke},
    round::{Delivery, Round},
};
use std::time::{Duration, Instant};

fn stroke(x: u32) -> Stroke {
    Stroke {
        start: Point { x, y: 2 },
        end: Point { x, y: 3 },
        color: Color::Black,
        width: 2,
    }
}
fn setup(now: Instant) -> (Round, Vec<Delivery>) {
    let mut r = Round::new();
    for id in 1..=3 {
        r.join(id).unwrap();
    }
    r.assign(1, Half::Left).unwrap();
    r.assign(2, Half::Right).unwrap();
    let out = r
        .start("secret".into(), Duration::from_secs(90), now)
        .unwrap();
    (r, out)
}
fn messages(out: &[Delivery], id: u64) -> Vec<&ServerMessage> {
    out.iter()
        .filter(|d| d.session == id)
        .map(|d| &d.message)
        .collect()
}

#[test]
fn lifecycle_privacy_and_order() {
    let now = Instant::now();
    let (mut r, start) = setup(now);
    assert!(messages(&start, 1)
        .iter()
        .any(|m| matches!(m, ServerMessage::Prompt { .. })));
    assert!(!messages(&start, 3)
        .iter()
        .any(|m| matches!(m, ServerMessage::Prompt { .. })));
    assert!(r.assign(3, Half::Left).is_err());
    assert!(r.remove(Half::Left).is_err());
    let (ok, out) = r.submit(1, 1, 1, 1, stroke(10), now);
    assert!(ok.is_ok());
    assert_eq!(messages(&out, 1).len(), 1);
    assert!(messages(&out, 2).is_empty());
    assert_eq!(messages(&out, 3).len(), 1);
    let (ok, out) = r.submit(2, 1, 1, 1, stroke(600), now);
    assert!(ok.is_ok());
    assert!(matches!(
        messages(&out, 3)[0],
        ServerMessage::StrokeAccepted {
            sequence: 2,
            author: Half::Right,
            ..
        }
    ));
    assert!(r.submit(3, 1, 1, 1, stroke(10), now).0.is_err());
    assert!(r.submit(1, 1, 1, 1, stroke(10), now).0.is_err());
    assert!(r.submit(1, 1, 1, 2, stroke(600), now).0.is_err());
    let end = r.advance(now + Duration::from_secs(90));
    assert_eq!(r.phase(), Phase::Ended);
    assert_eq!(
        messages(&end, 1)
            .iter()
            .filter(|m| matches!(m, ServerMessage::StrokeAccepted { .. }))
            .count(),
        2
    );
    assert!(
        matches!(messages(&end,3).last(), Some(ServerMessage::RoundEnded { prompt, .. }) if prompt == "secret")
    );
    assert!(r.advance(now + Duration::from_secs(91)).is_empty());
    assert!(r
        .submit(1, 1, 1, 3, stroke(10), now + Duration::from_secs(91))
        .0
        .is_err());
}

#[test]
fn reconnect_reserves_slot_filters_replay_and_invalidates_old_connection() {
    let now = Instant::now();
    let (mut r, _) = setup(now);
    r.submit(1, 1, 1, 1, stroke(1), now).0.unwrap();
    r.disconnect(1, 1).unwrap();
    r.submit(2, 1, 1, 1, stroke(600), now).0.unwrap();
    let (generation, out) = r.reconnect(1, now).unwrap();
    assert_eq!(generation, 2);
    assert_eq!(
        messages(&out, 1)
            .iter()
            .filter(|m| matches!(m, ServerMessage::StrokeAccepted { .. }))
            .count(),
        1
    );
    assert!(messages(&out, 1).iter().any(|m| matches!(
        m,
        ServerMessage::ReplayComplete {
            through_sequence: 2,
            ..
        }
    )));
    assert!(r.submit(1, 1, 1, 2, stroke(1), now).0.is_err());
    assert!(r.submit(1, 2, 1, 2, stroke(1), now).0.is_ok());
    r.disconnect(1, 2).unwrap();
    let (_, out) = r.reconnect(1, now + Duration::from_secs(90)).unwrap();
    assert_eq!(
        messages(&out, 1)
            .iter()
            .filter(|m| matches!(m, ServerMessage::StrokeAccepted { .. }))
            .count(),
        3
    );
    assert!(messages(&out, 1)
        .iter()
        .any(|m| matches!(m, ServerMessage::RoundEnded { .. })));
}

#[test]
fn deadline_is_checked_on_submission_and_reset_aborts_without_reveal() {
    let now = Instant::now();
    let (mut r, _) = setup(now);
    let (result, out) = r.submit(1, 1, 1, 1, stroke(1), now + Duration::from_secs(90));
    assert!(result.is_err());
    assert_eq!(r.phase(), Phase::Ended);
    assert!(out
        .iter()
        .any(|d| matches!(d.message, ServerMessage::RoundEnded { .. })));
    r.reset();
    r.assign(1, Half::Left).unwrap();
    r.assign(2, Half::Right).unwrap();
    r.start("another secret".into(), Duration::from_secs(10), now)
        .unwrap();
    let out = r.reset();
    assert!(!out.iter().any(|d| matches!(
        d.message,
        ServerMessage::RoundEnded { .. } | ServerMessage::Prompt { .. }
    )));
    assert!(r.advance(now + Duration::from_secs(11)).is_empty());
    r.assign(1, Half::Left).unwrap();
    assert_eq!(r.remove(Half::Left).unwrap(), 1);
    assert!(r.reconnect(1, now).is_err());
}

#[test]
fn start_requires_both_connected_and_invalid_settings_do_not_mutate() {
    let now = Instant::now();
    let mut r = Round::new();
    r.join(1).unwrap();
    r.join(2).unwrap();
    r.assign(1, Half::Left).unwrap();
    r.assign(2, Half::Right).unwrap();
    r.disconnect(2, 1).unwrap();
    assert!(r
        .start("secret".into(), Duration::from_secs(1), now)
        .is_err());
    r.reconnect(2, now).unwrap();
    assert!(r.start("".into(), Duration::from_secs(1), now).is_err());
    assert_eq!(r.phase(), Phase::Lobby);
    assert_eq!(r.round_id(), 0);
}
