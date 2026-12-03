//! Download counts from the package registries a project is published to.
//!
//! Nothing here runs unless packages are listed in the settings. Each registry
//! is sent the package's name and nothing else.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registry {
    Npm,
    Crates,
    Pypi,
}

impl Registry {
    /// The short name a package is listed under in the settings.
    pub fn id(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Crates => "crates",
            Self::Pypi => "pypi",
        }
    }
}

/// A package as the settings list it: `npm:name`, `crates:name` or `pypi:name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub registry: Registry,
    pub name: String,
}

impl Package {
    pub fn parse(spec: &str) -> Option<Self> {
        let (registry, name) = spec.trim().split_once(':')?;
        let registry = match registry.trim().to_ascii_lowercase().as_str() {
            "npm" => Registry::Npm,
            "crates" | "crates.io" | "cargo" => Registry::Crates,
            "pypi" | "pip" => Registry::Pypi,
            _ => return None,
        };
        let name = name.trim();
        // The name becomes part of an address, so only what a package name can hold is let through.
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        let fits = match registry {
            Registry::Npm => match name.strip_prefix('@').map(|scoped| scoped.split_once('/')) {
                Some(Some((scope, rest))) => {
                    !scope.is_empty()
                        && !rest.is_empty()
                        && (scope.chars().chain(rest.chars())).all(plain)
                }
                Some(None) => false,
                None => name.chars().all(plain),
            },
            _ => name.chars().all(plain),
        };
        (fits && !name.is_empty() && !name.starts_with('.')).then(|| Self {
            registry,
            name: name.to_string(),
        })
    }

    /// How the package is written in the settings.
    pub fn spec(&self) -> String {
        format!("{}:{}", self.registry.id(), self.name)
    }

    /// The package's own page on its registry.
    pub fn url(&self) -> String {
        match self.registry {
            Registry::Npm => format!("https://www.npmjs.com/package/{}", self.name),
            Registry::Crates => format!("https://crates.io/crates/{}", self.name),
            Registry::Pypi => format!("https://pypi.org/project/{}/", self.name),
        }
    }
}

/// What a registry says about a package's downloads.
#[derive(Debug, Clone, Default)]
pub struct Counts {
    /// Downloads since the package was published, where the registry keeps that number.
    pub total: Option<i64>,
    /// Downloads on each UTC day the registry still reports, as YYYY-MM-DD.
    pub days: Vec<(String, i64)>,
}

async fn fetch<T: DeserializeOwned>(http: &Client, url: &str) -> Result<T> {
    let resp = http.get(url).send().await?;
    if resp.status() == StatusCode::NOT_FOUND {
        bail!("no such package");
    }
    Ok(resp.error_for_status()?.json().await?)
}

/// Reads a package's downloads. `long` asks for as much history as the registry gives,
/// for a package seen for the first time or not read for a while.
pub async fn downloads(http: &Client, package: &Package, long: bool) -> Result<Counts> {
    let name = &package.name;
    match package.registry {
        Registry::Npm => {
            #[derive(Deserialize)]
            struct Range {
                downloads: Vec<Day>,
            }
            #[derive(Deserialize)]
            struct Day {
                day: String,
                downloads: i64,
            }
            let span = if long { "last-year" } else { "last-month" };
            let range: Range = fetch(
                http,
                &format!("https://api.npmjs.org/downloads/range/{span}/{name}"),
            )
            .await?;
            Ok(Counts {
                total: None,
                days: range
                    .downloads
                    .into_iter()
                    .map(|d| (d.day, d.downloads))
                    .collect(),
            })
        }
        Registry::Crates => {
            #[derive(Deserialize)]
            struct About {
                #[serde(rename = "crate")]
                krate: Krate,
            }
            #[derive(Deserialize)]
            struct Krate {
                downloads: i64,
            }
            #[derive(Deserialize)]
            struct Recent {
                version_downloads: Vec<Day>,
                meta: Meta,
            }
            #[derive(Deserialize)]
            struct Meta {
                extra_downloads: Vec<Day>,
            }
            #[derive(Deserialize)]
            struct Day {
                date: String,
                downloads: i64,
            }
            let base = format!("https://crates.io/api/v1/crates/{name}");
            let about: About = fetch(http, &base).await?;
            let recent: Recent = fetch(http, &format!("{base}/downloads")).await?;
            // Each version reports its own days, and the older versions share one more list.
            let mut days: BTreeMap<String, i64> = BTreeMap::new();
            for day in recent
                .version_downloads
                .into_iter()
                .chain(recent.meta.extra_downloads)
            {
                *days.entry(day.date).or_default() += day.downloads;
            }
            Ok(Counts {
                total: Some(about.krate.downloads),
                days: days.into_iter().collect(),
            })
        }
        Registry::Pypi => {
            #[derive(Deserialize)]
            struct Overall {
                data: Vec<Day>,
            }
            #[derive(Deserialize)]
            struct Day {
                date: String,
                downloads: i64,
            }
            let overall: Overall = fetch(
                http,
                &format!("https://pypistats.org/api/packages/{name}/overall?mirrors=false"),
            )
            .await?;
            Ok(Counts {
                total: None,
                days: overall
                    .data
                    .into_iter()
                    .map(|d| (d.date, d.downloads))
                    .collect(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Package, Registry};

    #[test]
    fn packages_are_read_from_the_settings() {
        let npm = Package::parse(" npm: @sveltejs/kit ").unwrap();
        assert_eq!(
            (npm.registry, npm.name.as_str()),
            (Registry::Npm, "@sveltejs/kit")
        );
        assert_eq!(npm.spec(), "npm:@sveltejs/kit");
        assert_eq!(
            Package::parse("Crates:serde_json").unwrap().url(),
            "https://crates.io/crates/serde_json"
        );
        assert_eq!(
            Package::parse("pip:requests").unwrap().spec(),
            "pypi:requests"
        );
        for wrong in [
            "seedcake",
            "gem:rails",
            "npm:",
            "npm:../etc",
            "npm:@scope",
            "npm:a/b",
            "crates:a b",
            "pypi:name?x=1",
        ] {
            assert_eq!(Package::parse(wrong), None, "{wrong}");
        }
    }
}
