use super::*;

fn phase(name: &'static str, cause: Error) -> Error {
    Error::Phase(name, Box::new(cause))
}

fn combined(first: Error, second: Error) -> Error {
    Error::Cleanup(Box::new(first), Box::new(second))
}

fn failed_change(script: Script, release: Result<(), Error>, expected: Error) -> adapter::Audit {
    let mut fault = Some((script, release));
    let mut source = Scripted::new(8, move |generation, _| match generation {
        1 => (capture([A, A]), Ok(())),
        2 => fault.take().unwrap(),
        _ => panic!("retired source attempted another claim"),
    });
    source.change(requests([A, A])).unwrap();
    check_frame(&source.pull().unwrap(), [A, A], 8, 1);
    source.change(requests([B, B])).unwrap();
    assert_eq!(source.pull(), Err(SourceError::CaptureFailed));
    assert_eq!(source.failure, Some(expected));
    assert!(source.plan.is_none());
    assert_eq!(source.pull(), Err(SourceError::Stopped));
    assert_eq!(source.change(requests([A, A])), Err(SourceError::Stopped));
    assert_eq!(source.generation, 2);
    let mut fresh = Scripted::new(9, |_, _| (capture([B, B]), Ok(())));
    fresh.change(requests([B, B])).unwrap();
    check_frame(&fresh.pull().unwrap(), [B, B], 9, 1);
    source.audit
}

#[test]
fn changed_or_malformed_handshake_cannot_reuse_the_accepted_plan() {
    for offset in [62, 67, 121] {
        let mut bytes = fixture();
        bytes[offset] ^= 1;
        let mut script = handshake(bytes);
        script.0.truncate(7); // stop before the final echo; no setup
        let audit = failed_change(script, Ok(()), Error::GainLayout);
        assert!(audit.phases.is_empty());
    }
}

#[test]
fn partial_gain_programming_never_requests_samples_or_commits_a_frame() {
    // Last fine write and its ACK in setup(), including the extra descriptor fragment.
    for (index, step, cause) in [
        (25, ShortWrite, Error::ShortTransfer),
        (26, Failure(Error::Timeout), Error::Timeout),
        (26, Failure(Error::Disconnected), Error::Disconnected),
        (26, In(vec![2, 1, 4, 1]), Error::Ack),
        (26, In(vec![2, 2, 4, 16]), Error::Ack),
    ] {
        let mut script = setup([B, B]);
        script.0.truncate(index);
        script.0.push_back(step);
        script.stops();
        let audit = failed_change(script, Ok(()), phase("fine gain", cause));
        assert_eq!(
            audit.phases,
            [
                "scope start",
                "channel enable",
                "channel enable",
                "sample rate",
                "coarse gain",
                "coarse gain",
                "fine gain",
                "attempt CH2 off",
                "CH2 off",
                "attempt CH1 off",
                "CH1 off"
            ]
        );
    }
}

#[test]
fn truncated_or_disconnected_data_drains_and_preserves_all_cleanup_errors() {
    let mut short = setup([B, B]);
    short
        .0
        .extend([Samples(vec![1]), Samples(vec![]), Samples(vec![0; 36_863])]);
    short.stops();
    let audit = failed_change(short, Ok(()), phase("sample read", Error::ShortTransfer));
    assert!(audit.phases.ends_with(&[
        "capture requested",
        "attempt CH2 off",
        "CH2 off",
        "attempt CH1 off",
        "CH1 off"
    ]));

    let mut script = setup([B, B]);
    script
        .0
        .extend([Failure(Error::Disconnected), Failure(Error::Timeout)]);
    script.stops();
    let n = script.0.len();
    script.0[n - 3] = Failure(Error::Timeout);
    script.0[n - 1] = Failure(Error::Interrupted);
    let shutdown = combined(
        combined(
            phase("drain", Error::Timeout),
            phase("CH2 off", Error::Timeout),
        ),
        phase("CH1 off", Error::Interrupted),
    );
    let error = combined(
        combined(phase("sample read", Error::Disconnected), shutdown),
        phase("release interface", Error::Usb),
    );
    let audit = failed_change(script, Err(Error::Usb), error);
    assert!(
        audit
            .phases
            .ends_with(&["capture requested", "attempt CH2 off", "attempt CH1 off"])
    );
}

#[test]
fn completed_samples_are_withheld_on_stop_or_release_failure() {
    let mut script = capture([B, B]);
    let n = script.0.len();
    script.0[n - 3] = Failure(Error::Timeout);
    let audit = failed_change(script, Ok(()), phase("CH2 off", Error::Timeout));
    assert!(audit.phases.ends_with(&[
        "sample transfer complete",
        "attempt CH2 off",
        "attempt CH1 off",
        "CH1 off"
    ]));
    let audit = failed_change(
        capture([B, B]),
        Err(Error::Usb),
        phase("release interface", Error::Usb),
    );
    assert!(
        audit
            .phases
            .ends_with(&["CH2 off", "attempt CH1 off", "CH1 off"])
    );
}
