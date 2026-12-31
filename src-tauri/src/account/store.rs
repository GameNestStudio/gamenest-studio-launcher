//! The account's copy on this PC: what the server said last (`overview.json`) and what has not
//! reached it yet (`queue.json`), under `accounts/<user id>/`. The library the launcher shows is
//! both together, so playtime counts the moment a game closes, online or not.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::state::LibraryEntry;
use crate::storage::{check_id, load_json, now_iso, save_json};

const CURRENT_STAYS: &str = "Das angemeldete Konto lässt sich so nicht entfernen.";

const LIST_UNREADABLE: &str = "Die Liste der gemerkten Konten auf diesem PC lässt sich nicht lesen.";

const ACCOUNTS_DIR: &str = "accounts";
const CURRENT_FILE: &str = "current.json";
const REMEMBERED_FILE: &str = "remembered.json";
const OVERVIEW_FILE: &str = "overview.json";
const QUEUE_FILE: &str = "queue.json";
const REJECTED_FILE: &str = "rejected.log";

/// The server takes play sessions of at most 24 hours.
const MAX_PIECE_SECONDS: i64 = 24 * 3600;

/// Fixed forever: the import session of a game gets the same id on every PC and every try,
/// so the server counts the old playtime only once.
pub const IMPORT_NAMESPACE: Uuid = Uuid::from_u128(0x3b6f2e1a_8c4d_4f7a_9e2b_5d1c7a9f0e64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AccountInfo {
    pub user_id: String,
    pub email: String,
    pub username: Option<String>,
    pub member_since: Option<String>,
}

/// An account this PC remembers for switching.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Remembered {
    #[serde(flatten)]
    pub info: AccountInfo,
    pub last_used_at: String,
}

/// One game as `launcher_overview` returns it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerGame {
    pub game_id: String,
    pub added_at: String,
    pub playtime_seconds: i64,
    pub last_played_at: Option<String>,
    #[serde(default)]
    pub unlocked: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Overview {
    pub games: Vec<ServerGame>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SessionKind {
    Play,
    Import,
}

/// Something that has not reached the server yet. Times are RFC 3339 in UTC, ending in `Z`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Pending {
    Add { game_id: String, at: String },
    Session { id: Uuid, game_id: String, started_at: String, ended_at: String, kind: SessionKind },
    Unlock { game_id: String, achievement_id: String, unlocked_at: String },
}

pub struct LocalAccount {
    pub info: AccountInfo,
    pub overview: Overview,
    pub queue: Vec<Pending>,
    accounts: PathBuf,
    dir: PathBuf,
}

impl LocalAccount {
    /// Makes this account the current one on this PC and loads what it left here before.
    pub fn open(root: &Path, info: AccountInfo) -> AppResult<Self> {
        check_id(&info.user_id)?;
        let accounts = root.join(ACCOUNTS_DIR);
        let dir = accounts.join(&info.user_id);
        fs::create_dir_all(&dir)?;
        let account = Self {
            overview: load_json(&dir.join(OVERVIEW_FILE)),
            queue: load_json(&dir.join(QUEUE_FILE)),
            info,
            accounts,
            dir,
        };
        account.save_info()?;
        Ok(account)
    }

    /// The account that was signed in last time; broken files count as empty.
    pub fn load_current(root: &Path) -> Option<Self> {
        let accounts = root.join(ACCOUNTS_DIR);
        let info: Option<AccountInfo> = load_json(&accounts.join(CURRENT_FILE));
        let info = info?;
        check_id(&info.user_id).ok()?;
        let dir = accounts.join(&info.user_id);
        Some(Self {
            overview: load_json(&dir.join(OVERVIEW_FILE)),
            queue: load_json(&dir.join(QUEUE_FILE)),
            info,
            accounts,
            dir,
        })
    }

    /// This account stops being the current one on this PC, and its folder goes too - unless
    /// `keep_unsent` and something still waits to be sent: then the folder stays, and the next
    /// `open` of this account picks the queue up again. Installed games and other files stay.
    pub fn close(self, keep_unsent: bool) -> AppResult<()> {
        let keep = keep_unsent && !self.queue.is_empty();
        if keep {
            // What only reached memory (a failed save) gets one more try.
            let _ = self.write(QUEUE_FILE, &self.queue);
        }
        gone(fs::remove_file(self.accounts.join(CURRENT_FILE)))?;
        if !keep {
            gone(fs::remove_dir_all(&self.dir))?;
        }
        // Removed only when nothing else is kept in it.
        let _ = fs::remove_dir(&self.accounts);
        Ok(())
    }

    /// Another account takes over: the folder stays for the next `open` of this one, and
    /// `current.json` is left for that account's `open` to overwrite.
    pub fn sleep(self) -> AppResult<()> {
        self.write(QUEUE_FILE, &self.queue)?;
        self.write(OVERVIEW_FILE, &self.overview)
    }

    /// Signed out without the player asking: the copy sleeps, and `current.json` goes too (if it
    /// still names this account), so the next start has no current account.
    pub fn sleep_signed_out(self) -> AppResult<()> {
        let current = self.accounts.join(CURRENT_FILE);
        let named: Option<AccountInfo> = load_json(&current);
        let still_current = named.is_some_and(|info| info.user_id == self.info.user_id);
        self.sleep()?;
        if still_current {
            gone(fs::remove_file(current))?;
        }
        Ok(())
    }

    pub fn push(&mut self, items: Vec<Pending>) -> AppResult<()> {
        if items.is_empty() {
            return Ok(());
        }
        self.queue.extend(items);
        self.write(QUEUE_FILE, &self.queue)
    }

    /// Removes exactly what was sent, once each; anything queued meanwhile stays.
    pub fn remove_sent(&mut self, sent: &[Pending]) -> AppResult<()> {
        for item in sent {
            if let Some(index) = self.queue.iter().position(|queued| queued == item) {
                self.queue.remove(index);
            }
        }
        self.write(QUEUE_FILE, &self.queue)
    }

    pub fn set_overview(&mut self, overview: Overview) -> AppResult<()> {
        self.overview = overview;
        self.write(OVERVIEW_FILE, &self.overview)
    }

    pub fn set_profile(&mut self, username: String, member_since: String) -> AppResult<()> {
        self.info.username = Some(username);
        self.info.member_since = Some(member_since);
        self.save_info()
    }

    /// What the server refused for good, one line each, so nothing vanishes without a trace.
    pub fn log_rejected(&self, lines: &[String]) -> AppResult<()> {
        if lines.is_empty() {
            return Ok(());
        }
        fs::create_dir_all(&self.dir)?;
        let mut file = fs::OpenOptions::new().create(true).append(true).open(self.dir.join(REJECTED_FILE))?;
        let now = now_iso();
        for line in lines {
            writeln!(file, "{now} {line}")?;
        }
        Ok(())
    }

    /// The server's copy plus everything still queued.
    pub fn library(&self) -> Vec<LibraryEntry> {
        let mut games: BTreeMap<String, LibraryEntry> = BTreeMap::new();
        let mut seconds: BTreeMap<String, i64> = BTreeMap::new();
        for game in &self.overview.games {
            seconds.insert(game.game_id.clone(), game.playtime_seconds.max(0));
            games.insert(
                game.game_id.clone(),
                LibraryEntry {
                    game_id: game.game_id.clone(),
                    added_at: game.added_at.clone(),
                    playtime_minutes: 0.0,
                    last_played_at: game.last_played_at.clone(),
                    unlocked: game.unlocked.clone(),
                },
            );
        }
        for item in &self.queue {
            let (game_id, first_time) = match item {
                Pending::Add { game_id, at } => (game_id, at),
                Pending::Session { game_id, started_at, .. } => (game_id, started_at),
                Pending::Unlock { game_id, unlocked_at, .. } => (game_id, unlocked_at),
            };
            let entry = games.entry(game_id.clone()).or_insert_with(|| LibraryEntry {
                game_id: game_id.clone(),
                added_at: first_time.clone(),
                playtime_minutes: 0.0,
                last_played_at: None,
                unlocked: BTreeMap::new(),
            });
            match item {
                Pending::Add { .. } => {}
                Pending::Session { started_at, ended_at, .. } => {
                    *seconds.entry(game_id.clone()).or_default() += seconds_between(started_at, ended_at);
                    if later_wins(entry.last_played_at.as_deref(), ended_at) {
                        entry.last_played_at = Some(ended_at.clone());
                    }
                }
                Pending::Unlock { achievement_id, unlocked_at, .. } => {
                    if earlier_wins(entry.unlocked.get(achievement_id).map(String::as_str), unlocked_at) {
                        entry.unlocked.insert(achievement_id.clone(), unlocked_at.clone());
                    }
                }
            }
        }
        let mut library: Vec<LibraryEntry> = games
            .into_values()
            .map(|mut entry| {
                entry.playtime_minutes = seconds.get(&entry.game_id).copied().unwrap_or(0) as f64 / 60.0;
                entry
            })
            .collect();
        library.sort_by(|a, b| parse(&a.added_at).cmp(&parse(&b.added_at)).then_with(|| a.game_id.cmp(&b.game_id)));
        library
    }

    fn save_info(&self) -> AppResult<()> {
        fs::create_dir_all(&self.accounts)?;
        save_json(&self.accounts.join(CURRENT_FILE), &Some(&self.info))
    }

    fn write<T: Serialize>(&self, file: &str, value: &T) -> AppResult<()> {
        fs::create_dir_all(&self.dir)?;
        save_json(&self.dir.join(file), value)
    }
}

/// The remembered accounts, the last used one first. Without a list (as after 0.6.0) it is the
/// current account alone, and so it is with a list that cannot be read; that one stays as it is.
pub fn load_remembered(root: &Path) -> Vec<Remembered> {
    let accounts = root.join(ACCOUNTS_DIR);
    let saved = read_remembered(&accounts).unwrap_or(None);
    tidy(saved.unwrap_or_else(|| current_only(&accounts)))
}

/// Like `load_remembered`, for a change of the list. A list that cannot be read is an error:
/// rewritten from the current account alone, it would lose the sleeping ones.
fn remembered_to_change(root: &Path) -> AppResult<Vec<Remembered>> {
    let accounts = root.join(ACCOUNTS_DIR);
    let saved = read_remembered(&accounts)?;
    Ok(tidy(saved.unwrap_or_else(|| current_only(&accounts))))
}

/// `remembered.json` as saved; `None` only when there is none.
fn read_remembered(accounts: &Path) -> AppResult<Option<Vec<Remembered>>> {
    match fs::read(accounts.join(REMEMBERED_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|_| AppError::new(LIST_UNREADABLE)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(AppError::new(LIST_UNREADABLE)),
    }
}

/// The account in `current.json` as the only remembered one.
fn current_only(accounts: &Path) -> Vec<Remembered> {
    let current: Option<AccountInfo> = load_json(&accounts.join(CURRENT_FILE));
    current.map(|info| Remembered { info, last_used_at: used_now_stamp() }).into_iter().collect()
}

/// Valid ids only, the last used first, one entry per account.
fn tidy(mut remembered: Vec<Remembered>) -> Vec<Remembered> {
    remembered.retain(|entry| check_id(&entry.info.user_id).is_ok());
    remembered.sort_by_key(|entry| std::cmp::Reverse(parse(&entry.last_used_at)));
    let mut seen = HashSet::new();
    remembered.retain(|entry| seen.insert(entry.info.user_id.clone()));
    remembered
}

/// Remembers this account or refreshes what is shown of it; `used_now` moves it to the front.
/// What `info` does not know (no name yet, as right after a sign-in) keeps the stored value.
pub fn upsert_remembered(root: &Path, info: &AccountInfo, used_now: bool) -> AppResult<()> {
    check_id(&info.user_id)?;
    let mut remembered = remembered_to_change(root)?;
    match remembered.iter_mut().find(|entry| entry.info.user_id == info.user_id) {
        Some(entry) => {
            let known = std::mem::replace(&mut entry.info, info.clone());
            if entry.info.email.is_empty() {
                entry.info.email = known.email;
            }
            entry.info.username = entry.info.username.take().or(known.username);
            entry.info.member_since = entry.info.member_since.take().or(known.member_since);
            if used_now {
                entry.last_used_at = used_now_stamp();
            }
        }
        None => remembered.push(Remembered { info: info.clone(), last_used_at: used_now_stamp() }),
    }
    save_remembered(root, &remembered)
}

pub fn forget_remembered(root: &Path, user_id: &str) -> AppResult<()> {
    let mut remembered = remembered_to_change(root)?;
    remembered.retain(|entry| entry.info.user_id != user_id);
    save_remembered(root, &remembered)
}

/// How much a sleeping account still has to send.
pub fn sleeping_pending(root: &Path, user_id: &str) -> usize {
    if check_id(user_id).is_err() {
        return 0;
    }
    load_json::<Vec<Pending>>(&root.join(ACCOUNTS_DIR).join(user_id).join(QUEUE_FILE)).len()
}

/// Deletes a sleeping account's copy, unsent entries included. Never the current account's, and
/// not while the list cannot be read: the account would stay in it without its copy.
pub fn remove_sleeping(root: &Path, user_id: &str) -> AppResult<()> {
    check_id(user_id)?;
    let accounts = root.join(ACCOUNTS_DIR);
    read_remembered(&accounts)?;
    let current: Option<AccountInfo> = load_json(&accounts.join(CURRENT_FILE));
    if current.is_some_and(|info| info.user_id == user_id) {
        return Err(AppError::new(CURRENT_STAYS));
    }
    gone(fs::remove_dir_all(accounts.join(user_id)))
}

fn save_remembered(root: &Path, remembered: &[Remembered]) -> AppResult<()> {
    let accounts = root.join(ACCOUNTS_DIR);
    fs::create_dir_all(&accounts)?;
    save_json(&accounts.join(REMEMBERED_FILE), &remembered)
}

/// Finer than `now_iso`, so two switches within one second keep their order.
fn used_now_stamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

/// Something already gone counts as removed.
fn gone(result: std::io::Result<()>) -> AppResult<()> {
    match result {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// One play session as queue entries: pieces of at most 24 hours, each with its own id.
pub fn play_sessions(game_id: &str, started_at: DateTime<Utc>, duration: Duration) -> Vec<Pending> {
    let mut start = started_at.trunc_subsecs(0);
    let mut left = duration.as_secs_f64().round() as i64;
    let mut pieces = Vec::new();
    while left > 0 {
        let piece = left.min(MAX_PIECE_SECONDS);
        let end = start + chrono::Duration::seconds(piece);
        pieces.push(Pending::Session {
            id: Uuid::new_v4(),
            game_id: game_id.to_string(),
            started_at: iso(start),
            ended_at: iso(end),
            kind: SessionKind::Play,
        });
        start = end;
        left -= piece;
    }
    pieces
}

/// The library from before accounts (`library.json`) as queue entries. Ids the server would
/// refuse are left out: a refused game id would stop the queue for good.
pub fn import_items(old: &[LibraryEntry]) -> Vec<Pending> {
    let mut items = Vec::new();
    for entry in old.iter().filter(|entry| check_id(&entry.game_id).is_ok()) {
        let game_id = entry.game_id.clone();
        items.push(Pending::Add {
            game_id: game_id.clone(),
            at: normalize(&entry.added_at).unwrap_or_else(|| entry.added_at.clone()),
        });
        let seconds = (entry.playtime_minutes.max(0.0).round() as i64).saturating_mul(60);
        let end = entry.last_played_at.as_deref().and_then(parse).or_else(|| parse(&entry.added_at));
        if let (true, Some(end)) = (seconds > 0, end) {
            let end = end.trunc_subsecs(0);
            items.push(Pending::Session {
                id: Uuid::new_v5(&IMPORT_NAMESPACE, format!("gamenest-import:{game_id}").as_bytes()),
                game_id: game_id.clone(),
                started_at: iso(end - chrono::Duration::seconds(seconds)),
                ended_at: iso(end),
                kind: SessionKind::Import,
            });
        }
        for (achievement_id, at) in &entry.unlocked {
            if check_id(achievement_id).is_err() {
                continue;
            }
            if let Some(unlocked_at) = normalize(at) {
                items.push(Pending::Unlock {
                    game_id: game_id.clone(),
                    achievement_id: achievement_id.clone(),
                    unlocked_at,
                });
            }
        }
    }
    items
}

fn iso(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn parse(time: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(time).ok().map(|time| time.with_timezone(&Utc))
}

fn normalize(time: &str) -> Option<String> {
    parse(time).map(|time| iso(time.trunc_subsecs(0)))
}

fn seconds_between(started_at: &str, ended_at: &str) -> i64 {
    match (parse(started_at), parse(ended_at)) {
        (Some(start), Some(end)) => (end - start).num_seconds().max(0),
        _ => 0,
    }
}

/// Whether `candidate` replaces `current` as the later time. Compared as times, not as text: the
/// server writes `+00:00` and fractions, the queue `Z`. An unreadable candidate never wins, a
/// missing or unreadable current value always loses.
fn later_wins(current: Option<&str>, candidate: &str) -> bool {
    match (current.and_then(parse), parse(candidate)) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(current), Some(candidate)) => candidate > current,
    }
}

/// Like `later_wins`, for the earlier time.
fn earlier_wins(current: Option<&str>, candidate: &str) -> bool {
    match (current.and_then(parse), parse(candidate)) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(current), Some(candidate)) => candidate < current,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    const USER: &str = "6f1c2c1e-1111-4222-8333-944455556666";

    fn info() -> AccountInfo {
        AccountInfo { user_id: USER.into(), email: "spieler@example.test".into(), username: None, member_since: None }
    }

    fn server_game(game_id: &str, added_at: &str, seconds: i64, last: Option<&str>) -> ServerGame {
        ServerGame {
            game_id: game_id.into(),
            added_at: added_at.into(),
            playtime_seconds: seconds,
            last_played_at: last.map(str::to_string),
            unlocked: BTreeMap::new(),
        }
    }

    fn session(game_id: &str, started_at: &str, ended_at: &str) -> Pending {
        Pending::Session {
            id: Uuid::new_v4(),
            game_id: game_id.into(),
            started_at: started_at.into(),
            ended_at: ended_at.into(),
            kind: SessionKind::Play,
        }
    }

    fn account(root: &Path) -> LocalAccount {
        LocalAccount::open(root, info()).unwrap()
    }

    #[test]
    fn view_without_queue_matches_overview() {
        let dir = tempfile::tempdir().unwrap();
        let mut account = account(dir.path());
        let mut game = server_game("twisty-turvy", "2026-11-01T10:00:00+00:00", 1800, Some("2026-11-02T18:00:00+00:00"));
        game.unlocked.insert("first-flip".into(), "2026-11-02T17:00:00+00:00".into());
        account.set_overview(Overview { games: vec![game] }).unwrap();

        let library = account.library();

        assert_eq!(library.len(), 1);
        assert_eq!(library[0].game_id, "twisty-turvy");
        assert_eq!(library[0].added_at, "2026-11-01T10:00:00+00:00");
        assert_eq!(library[0].playtime_minutes, 30.0);
        assert_eq!(library[0].last_played_at.as_deref(), Some("2026-11-02T18:00:00+00:00"));
        assert_eq!(library[0].unlocked["first-flip"], "2026-11-02T17:00:00+00:00");
    }

    #[test]
    fn pending_session_counts_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let mut account = account(dir.path());
        account
            .set_overview(Overview {
                games: vec![server_game("twisty-turvy", "2026-11-01T10:00:00+00:00", 1800, Some("2026-11-02T18:00:00+00:00"))],
            })
            .unwrap();

        account.push(vec![session("twisty-turvy", "2026-12-06T09:50:00Z", "2026-12-06T10:00:00Z")]).unwrap();

        let library = account.library();
        assert_eq!(library[0].playtime_minutes, 40.0);
        assert_eq!(library[0].last_played_at.as_deref(), Some("2026-12-06T10:00:00Z"));
    }

    #[test]
    fn server_time_wins_when_it_is_later() {
        // Times from the server carry +00:00 and fractions; compared as times, not as text.
        let dir = tempfile::tempdir().unwrap();
        let mut account = account(dir.path());
        account
            .set_overview(Overview {
                games: vec![server_game("twisty-turvy", "2026-11-01T10:00:00+00:00", 0, Some("2026-12-06T12:00:00.5+00:00"))],
            })
            .unwrap();

        account.push(vec![session("twisty-turvy", "2026-12-06T09:50:00Z", "2026-12-06T10:00:00Z")]).unwrap();

        assert_eq!(account.library()[0].last_played_at.as_deref(), Some("2026-12-06T12:00:00.5+00:00"));
    }

    #[test]
    fn pending_add_shows_game() {
        let dir = tempfile::tempdir().unwrap();
        let mut account = account(dir.path());
        account
            .set_overview(Overview { games: vec![server_game("older", "2026-11-01T10:00:00+00:00", 0, None)] })
            .unwrap();

        account.push(vec![Pending::Add { game_id: "twisty-turvy".into(), at: "2026-12-06T10:00:00Z".into() }]).unwrap();

        let library = account.library();
        let ids: Vec<&str> = library.iter().map(|entry| entry.game_id.as_str()).collect();
        assert_eq!(ids, ["older", "twisty-turvy"]); // sorted by added_at
        assert_eq!(library[1].added_at, "2026-12-06T10:00:00Z");
        assert_eq!(library[1].playtime_minutes, 0.0);
        assert_eq!(library[1].last_played_at, None);
    }

    #[test]
    fn pending_unlock_keeps_earliest_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut account = account(dir.path());
        let mut game = server_game("twisty-turvy", "2026-11-01T10:00:00+00:00", 0, None);
        game.unlocked.insert("first-flip".into(), "2026-11-05T10:00:00+00:00".into());
        account.set_overview(Overview { games: vec![game] }).unwrap();

        account
            .push(vec![
                Pending::Unlock {
                    game_id: "twisty-turvy".into(),
                    achievement_id: "first-flip".into(),
                    unlocked_at: "2026-11-04T10:00:00Z".into(),
                },
                Pending::Unlock {
                    game_id: "twisty-turvy".into(),
                    achievement_id: "first-flip".into(),
                    unlocked_at: "2026-11-06T10:00:00Z".into(),
                },
                Pending::Unlock {
                    game_id: "twisty-turvy".into(),
                    achievement_id: "all-levels".into(),
                    unlocked_at: "2026-11-07T10:00:00Z".into(),
                },
            ])
            .unwrap();

        let unlocked = &account.library()[0].unlocked;
        assert_eq!(unlocked["first-flip"], "2026-11-04T10:00:00Z");
        assert_eq!(unlocked["all-levels"], "2026-11-07T10:00:00Z");
    }

    #[test]
    fn long_session_is_split_into_24h_pieces() {
        let start = Utc.with_ymd_and_hms(2026, 12, 5, 4, 0, 0).unwrap();

        let pieces = play_sessions("twisty-turvy", start, Duration::from_secs(30 * 3600));

        assert_eq!(pieces.len(), 2);
        let (Pending::Session { id: id1, started_at: s1, ended_at: e1, kind: k1, .. },
             Pending::Session { id: id2, started_at: s2, ended_at: e2, kind: k2, .. }) = (&pieces[0], &pieces[1])
        else {
            panic!("{pieces:?}");
        };
        assert_ne!(id1, id2);
        assert_eq!(s1, "2026-12-05T04:00:00Z");
        assert_eq!(e1, "2026-12-06T04:00:00Z");
        assert_eq!(s2, e1);
        assert_eq!(e2, "2026-12-06T10:00:00Z");
        assert_eq!((k1, k2), (&SessionKind::Play, &SessionKind::Play));
    }

    #[test]
    fn short_session_is_one_piece() {
        let start = Utc.with_ymd_and_hms(2026, 12, 6, 9, 15, 0).unwrap();

        let pieces = play_sessions("twisty-turvy", start, Duration::from_secs(45 * 60));

        assert_eq!(pieces.len(), 1);
        let Pending::Session { game_id, started_at, ended_at, kind, .. } = &pieces[0] else {
            panic!("{pieces:?}");
        };
        assert_eq!(game_id, "twisty-turvy");
        assert_eq!(started_at, "2026-12-06T09:15:00Z");
        assert_eq!(ended_at, "2026-12-06T10:00:00Z");
        assert_eq!(kind, &SessionKind::Play);
    }

    #[test]
    fn zero_length_session_is_dropped() {
        let start = Utc.with_ymd_and_hms(2026, 12, 6, 9, 15, 0).unwrap();
        assert!(play_sessions("twisty-turvy", start, Duration::from_millis(400)).is_empty());
    }

    fn old_entry(game_id: &str, minutes: f64, last: Option<&str>) -> LibraryEntry {
        LibraryEntry {
            game_id: game_id.into(),
            added_at: "2026-10-01T08:00:00Z".into(),
            playtime_minutes: minutes,
            last_played_at: last.map(str::to_string),
            unlocked: BTreeMap::new(),
        }
    }

    #[test]
    fn import_turns_old_library_into_queue() {
        let mut entry = old_entry("twisty-turvy", 90.0, Some("2026-11-20T21:30:00Z"));
        entry.unlocked.insert("first-flip".into(), "2026-11-20T21:00:00Z".into());

        let items = import_items(&[entry]);

        assert_eq!(items.len(), 3);
        assert_eq!(items[0], Pending::Add { game_id: "twisty-turvy".into(), at: "2026-10-01T08:00:00Z".into() });
        let Pending::Session { id, game_id, started_at, ended_at, kind } = &items[1] else {
            panic!("{items:?}");
        };
        assert_eq!(*id, Uuid::new_v5(&IMPORT_NAMESPACE, b"gamenest-import:twisty-turvy"));
        assert_eq!(game_id, "twisty-turvy");
        assert_eq!(ended_at, "2026-11-20T21:30:00Z");
        assert_eq!(started_at, "2026-11-20T20:00:00Z"); // 5400 s before
        assert_eq!(kind, &SessionKind::Import);
        assert_eq!(
            items[2],
            Pending::Unlock {
                game_id: "twisty-turvy".into(),
                achievement_id: "first-flip".into(),
                unlocked_at: "2026-11-20T21:00:00Z".into(),
            }
        );
    }

    #[test]
    fn import_without_last_played_ends_at_added_at() {
        let items = import_items(&[old_entry("twisty-turvy", 2.4, None)]); // rounds to 2 min
        let Pending::Session { started_at, ended_at, .. } = &items[1] else {
            panic!("{items:?}");
        };
        assert_eq!(ended_at, "2026-10-01T08:00:00Z");
        assert_eq!(started_at, "2026-10-01T07:58:00Z");
    }

    #[test]
    fn import_ids_are_fixed_per_game() {
        let first = import_items(&[old_entry("twisty-turvy", 10.0, None), old_entry("other-game", 10.0, None)]);
        let again = import_items(&[old_entry("twisty-turvy", 20.0, None)]);

        let id = |items: &[Pending], game: &str| {
            items.iter().find_map(|item| match item {
                Pending::Session { id, game_id, .. } if game_id == game => Some(*id),
                _ => None,
            })
        };
        assert_eq!(id(&first, "twisty-turvy"), id(&again, "twisty-turvy"));
        assert_ne!(id(&first, "twisty-turvy"), id(&first, "other-game"));
    }

    #[test]
    fn import_skips_zero_playtime_session() {
        let items = import_items(&[old_entry("twisty-turvy", 0.4, None)]); // rounds to 0
        assert_eq!(items, vec![Pending::Add { game_id: "twisty-turvy".into(), at: "2026-10-01T08:00:00Z".into() }]);
    }

    #[test]
    fn import_skips_ids_the_server_refuses() {
        let mut entry = old_entry("Bad Id!", 10.0, None);
        entry.unlocked.insert("ok".into(), "2026-11-20T21:00:00Z".into());
        let mut good = old_entry("twisty-turvy", 0.0, None);
        good.unlocked.insert("Bad Achievement".into(), "2026-11-20T21:00:00Z".into());

        let items = import_items(&[entry, good]);

        assert_eq!(items, vec![Pending::Add { game_id: "twisty-turvy".into(), at: "2026-10-01T08:00:00Z".into() }]);
    }

    #[test]
    fn queue_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut account = account(dir.path());
        let items = vec![
            Pending::Add { game_id: "twisty-turvy".into(), at: "2026-12-06T10:00:00Z".into() },
            session("twisty-turvy", "2026-12-06T09:50:00Z", "2026-12-06T10:00:00Z"),
        ];
        account.push(items.clone()).unwrap();
        account.set_profile("leo".into(), "2026-03-01T12:00:00+00:00".into()).unwrap();
        drop(account);

        let again = LocalAccount::load_current(dir.path()).unwrap();

        assert_eq!(again.queue, items);
        assert_eq!(again.info.user_id, USER);
        assert_eq!(again.info.username.as_deref(), Some("leo"));
        assert_eq!(again.info.member_since.as_deref(), Some("2026-03-01T12:00:00+00:00"));
    }

    #[test]
    fn nothing_saved_loads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(LocalAccount::load_current(dir.path()).is_none());
    }

    #[test]
    fn remove_sent_keeps_new_items() {
        let dir = tempfile::tempdir().unwrap();
        let mut account = account(dir.path());
        let first = session("twisty-turvy", "2026-12-06T09:00:00Z", "2026-12-06T09:30:00Z");
        let add = Pending::Add { game_id: "twisty-turvy".into(), at: "2026-12-06T08:00:00Z".into() };
        account.push(vec![add.clone(), first.clone()]).unwrap();
        let sent = account.queue.clone();
        // Played again while the first two were on their way.
        let new = session("twisty-turvy", "2026-12-06T10:00:00Z", "2026-12-06T10:30:00Z");
        account.push(vec![new.clone(), add.clone()]).unwrap();

        account.remove_sent(&sent).unwrap();

        assert_eq!(account.queue, vec![new.clone(), add.clone()]);
        assert_eq!(LocalAccount::load_current(dir.path()).unwrap().queue, vec![new, add]);
    }

    #[test]
    fn rejected_lines_are_appended_to_log() {
        let dir = tempfile::tempdir().unwrap();
        let account = account(dir.path());

        account.log_rejected(&["eins".into()]).unwrap();
        account.log_rejected(&["zwei".into(), "drei".into()]).unwrap();

        let log = std::fs::read_to_string(dir.path().join("accounts").join(USER).join("rejected.log")).unwrap();
        assert_eq!(log.lines().map(|line| line.rsplit(' ').next().unwrap()).collect::<Vec<_>>(), ["eins", "zwei", "drei"]);
    }

    #[test]
    fn close_removes_this_account_and_keeps_other_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("installs.json"), "[]").unwrap();
        std::fs::create_dir_all(dir.path().join("games").join("twisty-turvy")).unwrap();
        let mut account = account(dir.path());
        account.push(vec![Pending::Add { game_id: "twisty-turvy".into(), at: "2026-12-06T10:00:00Z".into() }]).unwrap();

        account.close(false).unwrap();

        assert!(!dir.path().join("accounts").exists());
        assert!(dir.path().join("installs.json").exists());
        assert!(dir.path().join("games").join("twisty-turvy").exists());
        assert!(LocalAccount::load_current(dir.path()).is_none());
    }

    #[test]
    fn close_keeping_unsent_leaves_queue_for_next_open() {
        let dir = tempfile::tempdir().unwrap();
        let mut account = account(dir.path());
        let add = Pending::Add { game_id: "twisty-turvy".into(), at: "2026-12-06T10:00:00Z".into() };
        account.push(vec![add.clone()]).unwrap();

        account.close(true).unwrap();

        assert!(LocalAccount::load_current(dir.path()).is_none());
        assert_eq!(LocalAccount::open(dir.path(), info()).unwrap().queue, vec![add]);
    }

    #[test]
    fn close_keeping_unsent_with_nothing_unsent_removes_everything() {
        let dir = tempfile::tempdir().unwrap();

        account(dir.path()).close(true).unwrap();

        assert!(!dir.path().join("accounts").exists());
    }

    #[test]
    fn broken_files_load_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let mut account = account(dir.path());
        account.push(vec![Pending::Add { game_id: "twisty-turvy".into(), at: "2026-12-06T10:00:00Z".into() }]).unwrap();
        let folder = dir.path().join("accounts").join(USER);
        std::fs::write(folder.join("overview.json"), "{kaputt").unwrap();
        std::fs::write(folder.join("queue.json"), "[{\"type\":\"unbekannt\"}]").unwrap();

        let again = LocalAccount::load_current(dir.path()).unwrap();

        assert!(again.overview.games.is_empty());
        assert!(again.queue.is_empty());
        assert!(again.library().is_empty());
    }

    #[test]
    fn broken_current_file_means_no_account() {
        let dir = tempfile::tempdir().unwrap();
        account(dir.path());
        // An id that would leave the accounts folder.
        std::fs::write(
            dir.path().join("accounts").join("current.json"),
            "{\"user_id\":\"../x\",\"email\":\"spieler@example.test\"}",
        )
        .unwrap();

        assert!(LocalAccount::load_current(dir.path()).is_none());
    }

    const OTHER: &str = "7a2d3d2f-2222-4333-9444-a55566667777";

    fn other() -> AccountInfo {
        AccountInfo { user_id: OTHER.into(), email: "zweite@example.test".into(), username: None, member_since: None }
    }

    fn ids(root: &Path) -> Vec<String> {
        load_remembered(root).into_iter().map(|entry| entry.info.user_id).collect()
    }

    #[test]
    fn remembered_starts_from_current() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_remembered(dir.path()).is_empty());
        account(dir.path());

        let remembered = load_remembered(dir.path());

        assert_eq!(remembered.len(), 1);
        assert_eq!(remembered[0].info, info());
        assert!(parse(&remembered[0].last_used_at).is_some());
        // A broken file counts like a missing one.
        std::fs::write(dir.path().join("accounts").join("remembered.json"), "{kaputt").unwrap();
        assert_eq!(ids(dir.path()), [USER]);
    }

    #[test]
    fn a_broken_remembered_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        account(dir.path());
        upsert_remembered(dir.path(), &other(), false).unwrap();
        LocalAccount::open(dir.path(), other()).unwrap().sleep().unwrap();
        account(dir.path()); // USER is the current one again
        let file = dir.path().join("accounts").join("remembered.json");
        std::fs::write(&file, "{kaputt").unwrap();

        // Rewritten from current.json alone, the list would lose the sleeping account.
        assert!(upsert_remembered(dir.path(), &info(), true).is_err());
        assert!(forget_remembered(dir.path(), USER).is_err());
        assert!(remove_sleeping(dir.path(), OTHER).is_err());

        // Listed, it is the current account alone, and listing writes nothing either.
        assert_eq!(ids(dir.path()), [USER]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{kaputt");
        assert!(dir.path().join("accounts").join(OTHER).exists());
    }

    #[test]
    fn a_missing_remembered_file_starts_from_the_current_account() {
        let dir = tempfile::tempdir().unwrap();
        account(dir.path());

        upsert_remembered(dir.path(), &other(), true).unwrap();

        assert_eq!(ids(dir.path()), [OTHER, USER]);
    }

    #[test]
    fn upsert_adds_and_updates() {
        let dir = tempfile::tempdir().unwrap();
        upsert_remembered(dir.path(), &info(), false).unwrap();
        upsert_remembered(dir.path(), &other(), true).unwrap();
        assert_eq!(ids(dir.path()), [OTHER, USER]);
        let before = load_remembered(dir.path());

        let renamed = AccountInfo { username: Some("leo".into()), ..info() };
        upsert_remembered(dir.path(), &renamed, false).unwrap();

        let after = load_remembered(dir.path());
        assert_eq!(ids(dir.path()), [OTHER, USER]);
        assert_eq!(after[1].info, renamed);
        assert_eq!(after[1].last_used_at, before[1].last_used_at);

        upsert_remembered(dir.path(), &renamed, true).unwrap();
        assert_eq!(ids(dir.path()), [USER, OTHER]);
    }

    #[test]
    fn remembered_drops_bad_ids_and_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let entry = |id: &str, name: &str, used: &str| {
            format!(r#"{{"user_id":"{id}","email":"x@example.test","username":"{name}","member_since":null,"last_used_at":"{used}"}}"#)
        };
        std::fs::create_dir_all(dir.path().join("accounts")).unwrap();
        let file = format!(
            "[{},{},{},{}]",
            entry("../x", "bad", "2026-12-04T10:00:00Z"),
            entry(USER, "old", "2026-12-01T10:00:00Z"),
            entry(OTHER, "b", "2026-12-02T10:00:00Z"),
            entry(USER, "new", "2026-12-03T10:00:00Z"),
        );
        std::fs::write(dir.path().join("accounts").join("remembered.json"), file).unwrap();

        let remembered = load_remembered(dir.path());

        assert_eq!(ids(dir.path()), [USER, OTHER]);
        assert_eq!(remembered[0].info.username.as_deref(), Some("new"));
    }

    #[test]
    fn forget_removes_only_that_one() {
        let dir = tempfile::tempdir().unwrap();
        account(dir.path());
        upsert_remembered(dir.path(), &info(), true).unwrap();
        upsert_remembered(dir.path(), &other(), true).unwrap();

        forget_remembered(dir.path(), OTHER).unwrap();
        assert_eq!(ids(dir.path()), [USER]);

        // An emptied list stays empty, although current.json still names an account.
        forget_remembered(dir.path(), USER).unwrap();
        assert!(load_remembered(dir.path()).is_empty());
    }

    #[test]
    fn sleep_keeps_folder_and_queue() {
        let dir = tempfile::tempdir().unwrap();
        let mut account = account(dir.path());
        let played = session("twisty-turvy", "2026-12-06T09:50:00Z", "2026-12-06T10:00:00Z");
        account.push(vec![played.clone()]).unwrap();
        let folder = dir.path().join("accounts").join(USER);
        // Sleeping writes both once more.
        std::fs::remove_file(folder.join("queue.json")).unwrap();

        account.sleep().unwrap();

        assert_eq!(load_json::<Vec<Pending>>(&folder.join("queue.json")), vec![played.clone()]);
        assert!(folder.join("overview.json").exists());
        assert_eq!(LocalAccount::load_current(dir.path()).unwrap().info, info());
        assert_eq!(LocalAccount::open(dir.path(), info()).unwrap().queue, vec![played]);
    }

    #[test]
    fn sleeping_pending_counts_the_queue() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(sleeping_pending(dir.path(), USER), 0);
        assert_eq!(sleeping_pending(dir.path(), "../x"), 0);

        let mut account = account(dir.path());
        account
            .push(vec![
                Pending::Add { game_id: "twisty-turvy".into(), at: "2026-12-06T10:00:00Z".into() },
                session("twisty-turvy", "2026-12-06T09:50:00Z", "2026-12-06T10:00:00Z"),
            ])
            .unwrap();
        account.sleep().unwrap();

        assert_eq!(sleeping_pending(dir.path(), USER), 2);
    }

    #[test]
    fn remove_sleeping_deletes_the_folder_only() {
        let dir = tempfile::tempdir().unwrap();
        account(dir.path());
        LocalAccount::open(dir.path(), other()).unwrap().sleep().unwrap();
        account(dir.path()); // USER is the current one again
        upsert_remembered(dir.path(), &other(), true).unwrap();
        let accounts = dir.path().join("accounts");

        remove_sleeping(dir.path(), OTHER).unwrap();

        assert!(!accounts.join(OTHER).exists());
        assert!(accounts.join(USER).exists());
        assert!(accounts.join("remembered.json").exists());
        remove_sleeping(dir.path(), OTHER).unwrap(); // already gone
        assert!(remove_sleeping(dir.path(), "..").is_err());
        assert!(accounts.exists());
    }

    #[test]
    fn remove_sleeping_refuses_the_current_account() {
        let dir = tempfile::tempdir().unwrap();
        account(dir.path());

        assert!(remove_sleeping(dir.path(), USER).is_err());

        assert!(dir.path().join("accounts").join(USER).exists());
        assert_eq!(LocalAccount::load_current(dir.path()).unwrap().info, info());
    }

    #[test]
    fn upsert_keeps_what_it_knew() {
        let dir = tempfile::tempdir().unwrap();
        let known = AccountInfo {
            username: Some("leo".into()),
            member_since: Some("2026-03-01T12:00:00+00:00".into()),
            ..info()
        };
        upsert_remembered(dir.path(), &known, false).unwrap();

        // As right after a sign-in: no name yet, and here an answer without e-mail.
        upsert_remembered(dir.path(), &AccountInfo { email: String::new(), ..info() }, true).unwrap();

        assert_eq!(load_remembered(dir.path())[0].info, known);

        let renamed = AccountInfo { username: Some("leo2".into()), email: "neu@example.test".into(), ..info() };
        upsert_remembered(dir.path(), &renamed, false).unwrap();

        let after = &load_remembered(dir.path())[0].info;
        assert_eq!(after.username.as_deref(), Some("leo2"));
        assert_eq!(after.email, "neu@example.test");
        assert_eq!(after.member_since, known.member_since);
    }

    #[test]
    fn a_signed_out_copy_sleeps_and_is_no_longer_current() {
        let dir = tempfile::tempdir().unwrap();
        let mut account = account(dir.path());
        let played = session("twisty-turvy", "2026-12-06T09:50:00Z", "2026-12-06T10:00:00Z");
        account.push(vec![played.clone()]).unwrap();

        account.sleep_signed_out().unwrap();

        assert!(LocalAccount::load_current(dir.path()).is_none());
        assert_eq!(sleeping_pending(dir.path(), USER), 1);
        assert_eq!(LocalAccount::open(dir.path(), info()).unwrap().queue, vec![played]);
    }

    #[test]
    fn a_signed_out_copy_leaves_another_current_account_alone() {
        let dir = tempfile::tempdir().unwrap();
        let stale = account(dir.path());
        LocalAccount::open(dir.path(), other()).unwrap();

        stale.sleep_signed_out().unwrap();

        assert_eq!(LocalAccount::load_current(dir.path()).unwrap().info, other());
        assert!(dir.path().join("accounts").join(USER).exists());
    }
}
