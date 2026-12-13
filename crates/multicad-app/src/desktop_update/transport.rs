//! Stable releases from the ToskCAD repository and verified runtime assets.

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    path::Path,
    time::Duration,
};
use ureq::{Agent, Body, http::Uri};

const OWNER: &str = "kellertobias";
const REPOSITORY: &str = "TOSKCAD";
const API: &str = "https://api.github.com/repos/kellertobias/TOSKCAD/releases/latest";
const RELEASE_BYTES: u64 = 1024 * 1024;
const CHECKSUM_BYTES: u64 = 512;
const PACKAGE_BYTES: u64 = 512 * 1024 * 1024;
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const ASSET_REDIRECTS: usize = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Package {
    MacosArm64,
    LinuxX64,
    LinuxArm64,
    WindowsX64Zip,
    WindowsX64Exe,
}

impl Package {
    pub fn target(self) -> &'static str {
        match self {
            Self::MacosArm64 => "macos-arm64",
            Self::LinuxX64 => "linux-x64",
            Self::LinuxArm64 => "linux-arm64",
            Self::WindowsX64Zip | Self::WindowsX64Exe => "windows-x64",
        }
    }

    fn filename(self, version: &Version) -> String {
        let extension = if self == Self::WindowsX64Exe {
            "exe"
        } else {
            "zip"
        };
        format!("multicad-{version}-{}.{extension}", self.target())
    }
}

#[derive(Clone, Debug)]
pub struct Offer {
    pub version: String,
    pub filename: String,
    pub size: u64,
    package_url: String,
    checksum_url: String,
    api_digest: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    published_at: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    state: String,
    digest: Option<String>,
}

/// A lookup runs on the desktop worker. A missing compatible release is quiet.
pub fn check(current: &str, package: Package) -> Result<Option<Offer>, String> {
    let current = Version::parse(current).map_err(|error| error.to_string())?;
    let response = client(LOOKUP_TIMEOUT)
        .get(API)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2026-03-10")
        .call()
        .map_err(|_| "Could not reach GitHub to check for updates".to_owned())?;
    if response.status().as_u16() == 404 {
        return Ok(None);
    }
    if response.status().as_u16() != 200 {
        return Err(format!(
            "GitHub update check returned HTTP {}",
            response.status().as_u16()
        ));
    }
    let bytes = read_bounded(response.into_body().into_reader(), RELEASE_BYTES)?;
    let release = serde_json::from_slice::<Release>(&bytes)
        .map_err(|_| "GitHub returned invalid release information".to_owned())?;
    select_offer(release, &current, package)
}

/// Stream and verify the exact asset. The destination appears only on success.
pub fn download(
    offer: &Offer,
    destination: &Path,
    progress: impl FnMut(u64, u64),
) -> Result<String, String> {
    download_with(offer, destination, progress, |url, timeout| {
        asset_body(&client(timeout), url).map(Body::into_reader)
    })
}

fn download_with<R: Read>(
    offer: &Offer,
    destination: &Path,
    progress: impl FnMut(u64, u64),
    mut fetch: impl FnMut(&str, Duration) -> Result<R, String>,
) -> Result<String, String> {
    let checksum = read_bounded(fetch(&offer.checksum_url, LOOKUP_TIMEOUT)?, CHECKSUM_BYTES)?;
    let expected = parse_checksum(&checksum, &offer.filename)?;
    if offer
        .api_digest
        .as_deref()
        .is_some_and(|digest| digest != expected)
    {
        return Err("The published checksum disagrees with GitHub’s asset digest".into());
    }
    let body = fetch(&offer.package_url, DOWNLOAD_TIMEOUT)?;
    store_verified(body, offer.size, expected, destination, progress)
}

fn client(timeout: Duration) -> Agent {
    Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent(concat!(
            "ToskCAD-desktop-updater/",
            env!("CARGO_PKG_VERSION")
        ))
        .timeout_global(Some(timeout))
        .timeout_connect(Some(LOOKUP_TIMEOUT))
        .timeout_recv_body(Some(Duration::from_secs(30)))
        .build()
        .into()
}

fn select_offer(
    release: Release,
    current: &Version,
    package: Package,
) -> Result<Option<Offer>, String> {
    if release.draft
        || release.prerelease
        || release.published_at.as_ref().is_none_or(String::is_empty)
    {
        return Ok(None);
    }
    let Some(tag_version) = release.tag_name.strip_prefix('v') else {
        return Ok(None);
    };
    let Ok(version) = Version::parse(tag_version) else {
        return Ok(None);
    };
    if !version.pre.is_empty()
        || !version.build.is_empty()
        || !version.cmp_precedence(current).is_gt()
    {
        return Ok(None);
    }
    let filename = package.filename(&version);
    let checksum_name = format!("{filename}.sha256");
    let Some(file) = find_asset(&release.assets, &filename, PACKAGE_BYTES)? else {
        return Ok(None);
    };
    let Some(checksum) = find_asset(&release.assets, &checksum_name, CHECKSUM_BYTES)? else {
        return Ok(None);
    };
    let package_url = browser_url(&file.browser_download_url, &release.tag_name, &filename)?;
    let checksum_url = browser_url(
        &checksum.browser_download_url,
        &release.tag_name,
        &checksum_name,
    )?;
    let api_digest = file.digest.as_deref().map(github_digest).transpose()?;
    Ok(Some(Offer {
        version: version.to_string(),
        filename,
        size: file.size,
        package_url,
        checksum_url,
        api_digest,
    }))
}

fn find_asset<'a>(
    assets: &'a [Asset],
    name: &str,
    limit: u64,
) -> Result<Option<&'a Asset>, String> {
    let mut matching = assets.iter().filter(|asset| asset.name == name);
    let Some(asset) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some()
        || asset.state != "uploaded"
        || asset.size == 0
        || asset.size > limit
    {
        return Err(format!(
            "GitHub returned invalid asset information for {name}"
        ));
    }
    Ok(Some(asset))
}

fn browser_url(value: &str, tag: &str, filename: &str) -> Result<String, String> {
    let invalid = || format!("GitHub returned a download URL outside the release for {filename}");
    let path = value
        .strip_prefix("https://github.com/")
        .ok_or_else(invalid)?;
    let mut parts = path.splitn(3, '/');
    let owner = parts.next().ok_or_else(invalid)?;
    let repository = parts.next().ok_or_else(invalid)?;
    let expected = format!("releases/download/{tag}/{filename}");
    if !owner.eq_ignore_ascii_case(OWNER)
        || !repository.eq_ignore_ascii_case(REPOSITORY)
        || parts.next() != Some(expected.as_str())
    {
        return Err(invalid());
    }
    Ok(value.to_owned())
}

fn allowed_asset_redirect(location: &str) -> bool {
    let Ok(uri) = location.parse::<Uri>() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    uri.scheme_str() == Some("https")
        && authority.as_str() == authority.host()
        && [
            "release-assets.githubusercontent.com",
            "objects.githubusercontent.com",
            "github-production-release-asset-2e65be.s3.amazonaws.com",
        ]
        .iter()
        .any(|host| authority.host().eq_ignore_ascii_case(host))
}

fn asset_body(agent: &Agent, url: &str) -> Result<Body, String> {
    let mut url = url.to_owned();
    for redirects in 0..=ASSET_REDIRECTS {
        let response = agent
            .get(url.as_str())
            .call()
            .map_err(|_| "Could not download the update from GitHub".to_owned())?;
        if response.status().as_u16() == 200 {
            return Ok(response.into_body());
        }
        if !response.status().is_redirection() {
            return Err(format!(
                "GitHub update download returned HTTP {}",
                response.status().as_u16()
            ));
        }
        if redirects == ASSET_REDIRECTS {
            break;
        }
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok());
        url = location
            .filter(|location| allowed_asset_redirect(location))
            .ok_or("GitHub redirected the download to an unrecognized location")?
            .to_owned();
    }
    Err("GitHub redirected the update download too many times".into())
}

fn read_bounded(reader: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("GitHub returned more update metadata than expected".into());
    }
    Ok(bytes)
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn github_digest(value: &str) -> Result<String, String> {
    value
        .strip_prefix("sha256:")
        .filter(|hash| valid_sha256(hash))
        .map(str::to_owned)
        .ok_or_else(|| "GitHub returned an invalid SHA-256 asset digest".into())
}

fn parse_checksum<'a>(bytes: &'a [u8], filename: &str) -> Result<&'a str, String> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|line| line.trim_end_matches(['\r', '\n']).split_once("  "))
        .filter(|(hash, name)| valid_sha256(hash) && *name == filename)
        .map(|(hash, _)| hash)
        .ok_or_else(|| "The published SHA-256 does not name this update package".into())
}

fn store_verified(
    mut reader: impl Read,
    size: u64,
    expected: &str,
    destination: &Path,
    mut progress: impl FnMut(u64, u64),
) -> Result<String, String> {
    let parent = destination
        .parent()
        .ok_or("Update download path has no parent folder")?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    let mut digest = Sha256::new();
    let mut bytes = 0;
    let mut buffer = vec![0; 64 * 1024];
    progress(bytes, size);
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("Could not finish the update download: {error}")),
        };
        bytes += count as u64;
        if bytes > size {
            return Err("The update is larger than the published package".into());
        }
        digest.update(&buffer[..count]);
        file.write_all(&buffer[..count])
            .map_err(|error| error.to_string())?;
        progress(bytes, size);
    }
    let actual = format!("{:x}", digest.finalize());
    if bytes != size || actual != expected {
        return Err("The download did not match the published size and SHA-256".into());
    }
    file.as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    file.persist_noclobber(destination)
        .map_err(|error| error.to_string())?;
    Ok(actual)
}

#[cfg(test)]
mod tests;
