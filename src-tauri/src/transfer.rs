//! Copies of the database: saving one, and adding one from another device.
//!
//! A copy holds what was collected and the settings. The access token is kept
//! elsewhere and is never part of it.

use std::path::Path;

use anyhow::{Result, bail};
use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;

use crate::db;
use crate::github::User;

/// How every SQLite file begins.
pub const SQLITE_START: &[u8] = b"SQLite format 3\0";

/// Writes a copy of the database to a path where no file exists yet.
pub fn export(conn: &Connection, to: &Path) -> Result<()> {
    conn.execute("VACUUM INTO ?1", [to.to_string_lossy()])?;
    Ok(())
}

/// What adding a copy brought in.
#[derive(Debug, Default, Serialize)]
pub struct Imported {
    pub events: i64,
    pub traffic_days: i64,
    /// When the copy's history begins, if that is earlier than this device's own.
    pub since: Option<String>,
}

/// The account a database is about, where `schema` is `main` or the attached copy.
fn account(conn: &Connection, schema: &str) -> Option<User> {
    let raw: String = conn
        .query_row(
            &format!("SELECT value FROM {schema}.meta WHERE key = 'account'"),
            [],
            |r| r.get(0),
        )
        .ok()?;
    serde_json::from_str(&raw).ok()
}

/// Brings a copy made by this or an older version up to the current tables.
fn prepare_copy(path: &Path) -> Result<()> {
    let copy = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let has_tables: i64 = copy.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('meta', 'events')",
        [],
        |r| r.get(0),
    )?;
    if has_tables != 2 {
        bail!("This file is not a copy made by Birdfeeder.");
    }
    if db::schema_version(&copy)? > db::CURRENT_VERSION {
        bail!("This copy was made by a newer Birdfeeder. Update this one first.");
    }
    db::prepare(&copy)
}

/// Adds the history in a copy to this database. What is already here stays unless the
/// copy holds a fuller count or a later reading of the same thing, and adding the same
/// copy twice changes nothing the second time.
///
/// The file at `path` is brought up to date in place, so it must be one the app may write to.
pub fn import(conn: &mut Connection, path: &Path) -> Result<Imported> {
    prepare_copy(path)?;
    conn.execute("ATTACH DATABASE ?1 AS other", [path.to_string_lossy()])?;
    let merged = merge(conn);
    conn.execute("DETACH DATABASE other", [])?;
    merged
}

fn merge(conn: &mut Connection) -> Result<Imported> {
    let Some(theirs) = account(conn, "other") else {
        bail!("This copy holds no account, so there is nothing in it to add.");
    };
    if let Some(ours) = account(conn, "main") {
        let same = if ours.id != 0 && theirs.id != 0 {
            ours.id == theirs.id
        } else {
            ours.login.eq_ignore_ascii_case(&theirs.login)
        };
        if !same {
            bail!(
                "This copy is about {}, and Birdfeeder is watching {} here.",
                theirs.login,
                ours.login
            );
        }
    }

    let tx = conn.transaction()?;
    let ours_since = db::meta_get(&tx, "tracking_since")?;
    let theirs_since: Option<String> = tx
        .query_row(
            "SELECT value FROM other.meta WHERE key = 'tracking_since'",
            [],
            |r| r.get(0),
        )
        .ok();

    // Stars, issues and the like are dated by GitHub and are the same on every device.
    // A count that went up or down was noticed by one device at one moment, so it is
    // taken only from the time before this device was watching.
    let events = tx.execute(
        "INSERT OR IGNORE INTO events
           (key, kind, repo_id, repo, actor, actor_avatar, subject, number, count, url, meta,
            occurred_at, read)
         SELECT key, kind, repo_id, repo, actor, actor_avatar, subject, number, count, url, meta,
                occurred_at, 1
         FROM other.events o
         WHERE NOT (
           (o.kind IN ('unstar', 'downloads', 'follower', 'unfollow')
             OR (o.kind = 'star' AND o.actor IS NULL))
           AND ?1 IS NOT NULL AND o.occurred_at >= ?1)",
        params![ours_since],
    )? as i64;

    let traffic_days: i64 = tx.query_row(
        "SELECT COUNT(*) FROM other.traffic_daily o
         WHERE NOT EXISTS (SELECT 1 FROM traffic_daily t
                            WHERE t.repo_id = o.repo_id AND t.date = o.date)",
        [],
        |r| r.get(0),
    )?;
    tx.execute_batch(
        "INSERT INTO traffic_daily (repo_id, date, views, view_uniques, clones, clone_uniques)
         SELECT repo_id, date, views, view_uniques, clones, clone_uniques
         FROM other.traffic_daily WHERE true
         ON CONFLICT (repo_id, date) DO UPDATE SET
           views = MAX(views, excluded.views),
           view_uniques = MAX(view_uniques, excluded.view_uniques),
           clones = MAX(clones, excluded.clones),
           clone_uniques = MAX(clone_uniques, excluded.clone_uniques);

         -- A fortnight's referrers and pages come whole from whichever device read them later.
         DROP TABLE IF EXISTS temp.later_readings;
         CREATE TEMP TABLE later_readings AS
         SELECT o.repo_id, o.period
         FROM (SELECT repo_id, period, MAX(date) AS date
               FROM (SELECT repo_id, period, date FROM other.traffic_referrers
                     UNION ALL
                     SELECT repo_id, period, date FROM other.traffic_pages)
               GROUP BY repo_id, period) o
         WHERE o.date > MAX(
           COALESCE((SELECT MAX(date) FROM main.traffic_referrers t
                      WHERE t.repo_id = o.repo_id AND t.period = o.period), ''),
           COALESCE((SELECT MAX(date) FROM main.traffic_pages t
                      WHERE t.repo_id = o.repo_id AND t.period = o.period), ''));

         DELETE FROM main.traffic_referrers
         WHERE (repo_id, period) IN (SELECT repo_id, period FROM temp.later_readings);
         DELETE FROM main.traffic_pages
         WHERE (repo_id, period) IN (SELECT repo_id, period FROM temp.later_readings);

         INSERT INTO main.traffic_referrers (repo_id, period, date, referrer, count, uniques)
         SELECT repo_id, period, date, referrer, count, uniques FROM other.traffic_referrers
         WHERE (repo_id, period) IN (SELECT repo_id, period FROM temp.later_readings);

         INSERT INTO main.traffic_pages (repo_id, period, date, path, title, count, uniques)
         SELECT repo_id, period, date, path, title, count, uniques FROM other.traffic_pages
         WHERE (repo_id, period) IN (SELECT repo_id, period FROM temp.later_readings);

         DROP TABLE temp.later_readings;

         INSERT OR IGNORE INTO repo_daily
           (repo_id, date, stars, forks, open_issues, open_prs, downloads)
         SELECT repo_id, date, stars, forks, open_issues, open_prs, downloads
         FROM other.repo_daily;

         INSERT OR IGNORE INTO account_daily (date, followers, stars, forks, downloads)
         SELECT date, followers, stars, forks, downloads FROM other.account_daily;

         INSERT INTO contributions (date, count)
         SELECT date, count FROM other.contributions WHERE true
         ON CONFLICT (date) DO UPDATE SET count = MAX(count, excluded.count);

         INSERT INTO package_daily (registry, name, date, downloads)
         SELECT registry, name, date, downloads FROM other.package_daily WHERE true
         ON CONFLICT (registry, name, date) DO UPDATE SET
           downloads = MAX(downloads, excluded.downloads);

         INSERT INTO sightings (id, noticed_at)
         SELECT id, noticed_at FROM other.sightings WHERE true
         ON CONFLICT (id) DO UPDATE SET noticed_at = MIN(noticed_at, excluded.noticed_at);

         INSERT OR IGNORE INTO people
           (login, name, company, followers, fetched_at, following, top_repo, top_repo_stars)
         SELECT login, name, company, followers, fetched_at, following, top_repo, top_repo_stars
         FROM other.people;",
    )?;

    let earlier = match (&ours_since, &theirs_since) {
        (Some(ours), Some(theirs)) => theirs < ours,
        (None, Some(_)) => true,
        _ => false,
    };
    if let (true, Some(since)) = (earlier, &theirs_since) {
        db::meta_set(&tx, "tracking_since", since)?;
    }
    tx.commit()?;
    Ok(Imported {
        events,
        traffic_days,
        since: theirs_since.filter(|_| earlier),
    })
}
