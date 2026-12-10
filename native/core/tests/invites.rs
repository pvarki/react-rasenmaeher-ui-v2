use enrollment_core::{
    EnrollmentError, is_deployment_url, parse_enrollment_input, parse_invite_link,
    parse_manual_invite, parse_sign_in_link,
};

#[test]
fn manual_entry_confirms_the_normalized_authorities() {
    let invite =
        parse_manual_invite(" https://JOIN.Example.org:8443/ ".into(), " ABC123 ".into()).unwrap();
    assert_eq!(invite.bootstrap_origin, "https://join.example.org:8443");
    assert_eq!(invite.code, "ABC123");
}

#[test]
fn manual_entry_adds_a_missing_https_scheme_only() {
    let invite = parse_manual_invite(" join.example.org ".into(), "ABC".into()).unwrap();
    assert_eq!(invite.bootstrap_origin, "https://join.example.org");
    assert!(parse_manual_invite("http://join.example.org".into(), "ABC".into()).is_err());
}

#[test]
fn printed_invites_allow_the_guides_option_and_preserve_the_code() {
    let invite =
        parse_invite_link("https://join.example.org/login?code=AbC%2B123&guides=off".into())
            .unwrap();
    assert_eq!(invite.bootstrap_origin, "https://join.example.org");
    assert_eq!(invite.code, "AbC+123");
    assert!(invite.guides_off);
}

#[test]
fn parses_links_pasted_into_either_field_without_combining_credentials() {
    let link = "https://join.example.org/login?code=ABC123&guides=off";
    for (deployment, code) in [(link, ""), ("", link), ("https://join.example.org", link)] {
        let invite = parse_enrollment_input(deployment.into(), code.into()).unwrap();
        assert_eq!(invite.bootstrap_origin, "https://join.example.org");
        assert_eq!(invite.code, "ABC123");
        assert!(invite.guides_off);
    }
    for (deployment, code) in [
        ("https://other.example.org", link),
        (link, "DIFFERENT"),
        ("https://join.example.org/login?code=A&code=B", ""),
    ] {
        assert!(parse_enrollment_input(deployment.into(), code.into()).is_err());
    }
}

#[test]
fn rejects_ambiguous_or_unexpected_input() {
    for link in [
        "http://join.example.org/login?code=ABC",
        "https://user@join.example.org/login?code=ABC",
        "https://@join.example.org/login?code=ABC",
        "https://join.example.org/login?code=ABC&code=DEF",
        "https://join.example.org/login?code=ABC#extra",
        "https://join.example.org/elsewhere?code=ABC",
        "https://join.example.org/login?code=%00",
        "https://mtls.join.example.org/login?code=ABC",
        "https://join.example.org./login?code=ABC",
        "https://127.0.0.1/login?code=ABC",
        "https://join.example.org\\login?code=ABC",
        "https://join.example.org/foo/../login?code=ABC",
        "https://join.example.org/login?code=%FF",
    ] {
        assert!(
            matches!(
                parse_invite_link(link.into()),
                Err(EnrollmentError::InvalidInvite)
            ),
            "{link}"
        );
    }
    assert!(
        parse_manual_invite("https://join.example.org/?code=wrong".into(), "ABC".into()).is_err()
    );
}

#[test]
fn a_sign_in_link_selects_the_enrolled_deployment_and_its_redirect() {
    let origins = vec![
        "https://other.example.org".to_string(),
        "https://join.example.org".to_string(),
    ];
    let authorize = "https://mas.join.example.org/authorize?client_id=c&redirect_uri=io.element.elementx%3A%2Fcallback&state=s";
    let link = format!(
        "odenroll://auth?url={}",
        url::form_urlencoded::byte_serialize(authorize.as_bytes()).collect::<String>()
    );
    let sign_in = parse_sign_in_link(link.clone(), origins.clone()).unwrap();
    assert_eq!(sign_in.origin, "https://join.example.org");
    assert_eq!(sign_in.redirect_uri, "io.element.elementx:/callback");
    assert_eq!(sign_in.url, authorize);

    let parent = vec!["https://example.org".to_string(), origins[1].clone()];
    let sign_in = parse_sign_in_link(link.clone(), parent).unwrap();
    assert_eq!(sign_in.origin, "https://join.example.org");

    for target in [
        "http://mas.join.example.org/authorize?redirect_uri=x",
        "https://user:pw@mas.join.example.org/authorize?redirect_uri=x", // pragma: allowlist secret
        "https://evil-join.example.org/authorize?redirect_uri=x",
        "https://join.example.org.evil.test/authorize?redirect_uri=x",
        "https://mas.join.example.org/authorize",
        "https://127.0.0.1/authorize?redirect_uri=x",
    ] {
        let link = format!(
            "odenroll://auth?url={}",
            url::form_urlencoded::byte_serialize(target.as_bytes()).collect::<String>()
        );
        assert!(
            matches!(
                parse_sign_in_link(link, origins.clone()),
                Err(EnrollmentError::InvalidSignInLink)
            ),
            "{target}"
        );
    }
    for link in [
        "https://auth?url=https%3A%2F%2Fjoin.example.org%2F%3Fredirect_uri%3Dx",
        "odenroll://other?url=https%3A%2F%2Fjoin.example.org%2F%3Fredirect_uri%3Dx",
        "odenroll://auth?url=https%3A%2F%2Fjoin.example.org%2F%3Fredirect_uri%3Dx&url=x",
    ] {
        assert!(
            parse_sign_in_link(link.into(), origins.clone()).is_err(),
            "{link}"
        );
    }
}

#[test]
fn deployment_urls_cover_subdomains_and_ports_only() {
    let origin = "https://join.example.org".to_string();
    for url in [
        "https://join.example.org/x",
        "https://kc.join.example.org:9443/realms",
        "https://A.B.JOIN.example.org/",
    ] {
        assert!(is_deployment_url(origin.clone(), url.into()), "{url}");
    }
    for url in [
        "https://example.org/",
        "https://evil-join.example.org/",
        "https://join.example.org.evil.test/",
        "http://join.example.org/",
        "https://u@join.example.org/",
        "io.element.elementx:/callback",
    ] {
        assert!(!is_deployment_url(origin.clone(), url.into()), "{url}");
    }
}
