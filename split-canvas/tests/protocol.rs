use split_canvas_phase1_prototype::protocol::*;

fn stroke() -> Stroke {
    Stroke {
        start: Point { x: 0, y: 0 },
        end: Point { x: 511, y: 767 },
        color: Color::Black,
        width: 1,
    }
}
fn context() -> SubmissionContext {
    SubmissionContext {
        round_id: 7,
        phase: Phase::Drawing,
        assigned_half: Some(Half::Left),
        before_deadline: true,
    }
}

#[test]
fn client_and_server_round_trip() {
    let client = Envelope {
        version: VERSION,
        message: ClientMessage::SubmitStroke {
            round_id: 7,
            command_id: 9,
            stroke: stroke(),
        },
    };
    let json = serde_json::to_vec(&client).unwrap();
    assert_eq!(parse_client(&json).unwrap(), client.message);
    let server = Envelope {
        version: VERSION,
        message: ServerMessage::StrokeAccepted {
            round_id: 7,
            sequence: 3,
            author: Half::Left,
            command_id: 9,
            stroke: stroke(),
        },
    };
    let decoded: Envelope<ServerMessage> =
        serde_json::from_slice(&serde_json::to_vec(&server).unwrap()).unwrap();
    assert_eq!(decoded, server);
}

#[test]
fn expanded_palette_round_trips_through_stroke_messages() {
    for color in [
        Color::Yellow,
        Color::Orange,
        Color::Pink,
        Color::Purple,
        Color::Brown,
        Color::Teal,
    ] {
        let mut colored = stroke();
        colored.color = color;
        let message = ClientMessage::SubmitStroke {
            round_id: 7,
            command_id: 9,
            stroke: colored,
        };
        let encoded = serde_json::to_vec(&Envelope {
            version: VERSION,
            message: message.clone(),
        })
        .unwrap();
        assert_eq!(parse_client(&encoded).unwrap(), message);
    }
}

#[test]
fn rejects_malformed_or_oversized_input() {
    for input in [
        r#"{"version":2,"message":{"type":"join","name":"a"}}"#,
        r#"{"version":1,"message":{"type":"join","name":" "}}"#,
        r#"{"version":1,"message":{"type":"join","name":"x","role":"admin"}}"#,
        r#"{"version":1,"message":{"type":"submit_stroke","round_id":1,"command_id":1,"stroke":{"start":{"x":-1,"y":0},"end":{"x":0,"y":0},"color":"black","width":1}}}"#,
    ] {
        assert!(parse_client(input.as_bytes()).is_err());
    }
    assert!(parse_client(&vec![b' '; MAX_MESSAGE_BYTES + 1]).is_err());
}

#[test]
fn rejects_unauthorized_invalid_and_late_strokes() {
    let mut msg = ClientMessage::SubmitStroke {
        round_id: 7,
        command_id: 1,
        stroke: stroke(),
    };
    assert!(validate_submission(&msg, &context()).is_ok());
    let mut c = context();
    c.assigned_half = None;
    assert!(validate_submission(&msg, &c).is_err());
    c.assigned_half = Some(Half::Right);
    assert!(validate_submission(&msg, &c).is_err());
    c = context();
    c.before_deadline = false;
    assert!(validate_submission(&msg, &c).is_err());
    c = context();
    c.round_id = 8;
    assert!(validate_submission(&msg, &c).is_err());
    if let ClientMessage::SubmitStroke { stroke, .. } = &mut msg {
        stroke.width = 0;
    }
    assert!(validate_submission(&msg, &context()).is_err());
}

#[test]
fn audience_drawing_state_has_no_prompt() {
    let json = serde_json::to_string(&audience_state(7, Phase::Drawing)).unwrap();
    assert!(!json.contains("prompt"));
}
