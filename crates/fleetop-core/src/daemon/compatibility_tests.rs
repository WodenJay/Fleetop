use super::*;

#[test]
fn pre_protocol_updates_are_recognized_without_guessing_the_target() {
    let request = serde_json::from_str::<Request>(r#"{"Update":"Stage"}"#).unwrap();
    assert!(matches!(request, Request::LegacyUpdate(_)));
}

#[test]
fn clients_require_matching_protocol_not_matching_release() -> io::Result<()> {
    for (protocol, compatible) in [(1, false), (2, false), (3, true), (4, false)] {
        let dir = crate::support::Home::new();
        let endpoint = endpoint(Some(dir.path()))?;
        #[cfg(windows)]
        let mut listener = endpoint.listen()?;
        #[cfg(unix)]
        let (mut listener, _owner) = endpoint.listen()?;
        let server = thread::spawn(move || -> io::Result<()> {
            let mut conn = BufReader::new(listener.accept()?);
            assert!(matches!(receive(&mut conn)?, Request::Info));
            send(
                &mut conn,
                serde_json::json!({"version":"99.0.0","protocol":protocol}),
            )
        });
        let result = Client::connect_isolated(dir.path());
        if compatible {
            assert!(result?.is_some());
        } else {
            let error = result
                .err()
                .expect("monitoring must not start on a protocol mismatch");
            assert_eq!(incompatible(&error), Some("99.0.0"));
        }
        server.join().unwrap()?;
    }
    Ok(())
}
