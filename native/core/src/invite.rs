use url::{Host, Url};

use crate::EnrollmentError;

#[derive(uniffi::Record)]
pub struct Invite {
    pub bootstrap_origin: String,
    pub browser_origin: String,
    pub code: String,
    pub guides_off: bool,
}

#[uniffi::export]
pub fn parse_manual_invite(
    deployment_url: String,
    code: String,
) -> Result<Invite, EnrollmentError> {
    let input = deployment_url.trim();
    // Users type the bare host name; another scheme, such as http, stays invalid.
    let input = if input.contains("://") {
        input.to_owned()
    } else {
        format!("https://{input}")
    };
    let url = parse_url(&input, "/")?;
    if url.query().is_some() {
        return Err(EnrollmentError::InvalidInvite);
    }
    invite_from_url(&url, code.trim())
}

#[uniffi::export]
pub fn parse_invite_link(link: String) -> Result<Invite, EnrollmentError> {
    let url = parse_url(link.trim(), "/login")?;
    let mut code = None;
    let mut guides = false;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "code" if code.is_none() => code = Some(value),
            "guides" if !guides && value == "off" => guides = true,
            _ => return Err(EnrollmentError::InvalidInvite),
        }
    }
    let mut invite = invite_from_url(&url, &code.ok_or(EnrollmentError::InvalidInvite)?)?;
    invite.guides_off = guides;
    Ok(invite)
}

#[uniffi::export]
pub fn parse_enrollment_input(
    deployment_url: String,
    code: String,
) -> Result<Invite, EnrollmentError> {
    if let Ok(invite) = parse_invite_link(deployment_url.clone()) {
        if code.trim().is_empty() || code.trim() == invite.code {
            return Ok(invite);
        }
        return Err(EnrollmentError::InvalidInvite);
    }
    if let Ok(invite) = parse_invite_link(code.clone()) {
        if deployment_url.trim().is_empty()
            || parse_manual_invite(deployment_url, invite.code.clone())?.bootstrap_origin
                == invite.bootstrap_origin
        {
            return Ok(invite);
        }
        return Err(EnrollmentError::InvalidInvite);
    }
    parse_manual_invite(deployment_url, code)
}

fn valid_code(code: &str) -> bool {
    !code.is_empty() && code.len() <= 256 && code.bytes().all(|byte| byte.is_ascii_graphic())
}

fn parse_url(input: &str, path: &str) -> Result<Url, EnrollmentError> {
    let invalid = EnrollmentError::InvalidInvite;
    if input.len() > 4096 || input.contains('\\') || input.chars().any(char::is_control) {
        return Err(invalid);
    }

    let (scheme, rest) = input
        .split_once("://")
        .ok_or(EnrollmentError::InvalidInvite)?;
    let authority_and_path = rest.split(['?', '#']).next().unwrap_or_default();
    let (authority, raw_path) = authority_and_path
        .split_once('/')
        .unwrap_or((authority_and_path, ""));
    if !scheme.eq_ignore_ascii_case("https")
        || authority.is_empty()
        || authority.contains(['@', '%'])
        || raw_path != &path[1..]
    {
        return Err(invalid);
    }

    let url = Url::parse(input).map_err(|_| EnrollmentError::InvalidInvite)?;
    if url.path() != path || url.fragment().is_some() || url.port() == Some(0) {
        return Err(invalid);
    }
    Ok(url)
}

fn invite_from_url(url: &Url, code: &str) -> Result<Invite, EnrollmentError> {
    if !valid_code(code) {
        return Err(EnrollmentError::InvalidInvite);
    }
    let domain = deployment_domain(url)?;
    let browser_host = format!("mtls.{domain}");
    let bootstrap_origin = url.origin().ascii_serialization();
    let mut browser = url.clone();
    browser
        .set_host(Some(&browser_host))
        .map_err(|_| EnrollmentError::InvalidInvite)?;
    Ok(Invite {
        bootstrap_origin,
        browser_origin: browser.origin().ascii_serialization(),
        code: code.to_owned(),
        guides_off: false,
    })
}

pub(crate) fn deployment_origin(input: &str) -> Result<String, EnrollmentError> {
    let url = parse_url(input.trim(), "/")?;
    if url.query().is_some() {
        return Err(EnrollmentError::InvalidInvite);
    }
    deployment_domain(&url)?;
    Ok(url.origin().ascii_serialization())
}

fn deployment_domain(url: &Url) -> Result<&str, EnrollmentError> {
    let Some(Host::Domain(domain)) = url.host() else {
        return Err(EnrollmentError::InvalidInvite);
    };
    if !domain.contains('.')
        || domain.len() > 248
        || domain.starts_with("mtls.")
        || domain.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return Err(EnrollmentError::InvalidInvite);
    }

    Ok(domain)
}

/// A sign-in that a deployment hands to the app with an `odenroll://auth?url=` link.
#[derive(uniffi::Record)]
pub struct SignInLink {
    /// The outer authorize URL. The app loads it in its web view.
    pub url: String,
    /// The redirect URI of the client. The web view stops when a navigation starts with it.
    pub redirect_uri: String,
    /// The origin of the enrolled deployment that the URL belongs to.
    pub origin: String,
}

/// Check a handoff link and find the enrolled deployment for its URL.
#[uniffi::export]
pub fn parse_sign_in_link(
    link: String,
    origins: Vec<String>,
) -> Result<SignInLink, EnrollmentError> {
    let invalid = EnrollmentError::InvalidSignInLink;
    let link = Url::parse(link.trim()).map_err(|_| invalid)?;
    if link.scheme() != "odenroll" || link.host_str() != Some("auth") {
        return Err(invalid);
    }
    let mut target = None;
    for (key, value) in link.query_pairs() {
        match key.as_ref() {
            "url" if target.is_none() => target = Some(value.into_owned()),
            _ => return Err(invalid),
        }
    }
    let target = target.ok_or(invalid)?;
    if target.len() > 8192 || target.chars().any(char::is_control) {
        return Err(invalid);
    }
    let url = Url::parse(&target).map_err(|_| invalid)?;
    let origin = origins
        .into_iter()
        .find(|origin| is_deployment_url(origin.clone(), url.to_string()))
        .ok_or(invalid)?;
    let redirect_uri = url
        .query_pairs()
        .find(|(key, _)| key == "redirect_uri")
        .map(|(_, value)| value.into_owned())
        .filter(|value| !value.is_empty())
        .ok_or(invalid)?;
    Ok(SignInLink {
        url: url.to_string(),
        redirect_uri,
        origin,
    })
}

/// True for an HTTPS URL on the deployment host or a subdomain of it, on any port,
/// without a user name or password.
#[uniffi::export]
pub fn is_deployment_url(origin: String, url: String) -> bool {
    let (Ok(origin), Ok(url)) = (Url::parse(&origin), Url::parse(&url)) else {
        return false;
    };
    let (Some(Host::Domain(domain)), Some(Host::Domain(host))) = (origin.host(), url.host()) else {
        return false;
    };
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && (host == domain
            || host
                .strip_suffix(domain)
                .is_some_and(|rest| rest.ends_with('.')))
}
