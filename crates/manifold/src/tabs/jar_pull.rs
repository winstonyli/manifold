//! The cookie jars' pull cycle on App: asking hosts for their cookies, parking answers until they arrive, and
//! saving the jars they changed.

use super::*;
use manifold_view_protocol::{PulledBody, SeedBody, StorageBody};

/// An engine answer parked until the tab's cookies arrive (`App::hold_for_cookies`).
pub(crate) enum Held {
    PageState(PageState),
    /// A swap's old engine answered `GetState`: the tab moves to this engine, at the tab's url (`finish_swap`).
    Snapshot(ViewKind),
}

/// How long a sleep or swap waits for the host's `Pulled` reply before going ahead without it: a second past the
/// longest honest answers, a CEF pull of an empty store (`EMPTY_PULL_TIMEOUT`) and a deep read (`DEEP_READ_WAIT`), so
/// that answer's storage still lands inside the hold (D6).
const COOKIE_HOLD: std::time::Duration =
    manifold_view_protocol::host_env::EMPTY_PULL_TIMEOUT.saturating_add(std::time::Duration::from_secs(1));
const _: () = assert!(manifold_view_protocol::host_env::DEEP_READ_WAIT.as_millis() < COOKIE_HOLD.as_millis());

/// The jar's cookies as the merge `Seed` a CEF process's start sends on its control link before its first browser
/// opens (`HostSpawn::process_seed`, plan D2): for a spawn of a control-link engine whose lease is `Join`, which may
/// find no live process to join (every sibling crashed but not yet ended) and would otherwise hold no cookies and look
/// signed out. Whether it starts is known only under the root's slot lock, so every such spawn carries it. `None`
/// for any other spawn.
pub(crate) fn process_seed(
    desc: &process_manager::ViewDesc,
    lease: Option<&process_manager::site_data::ProfileLease>,
    cookies: &[crate::jar::Cookie],
) -> Option<String> {
    let joins = lease.is_some_and(|lease| lease.seed == process_manager::site_data::Seed::Join);
    if !desc.control_link || !joins {
        return None;
    }
    let body = SeedBody { replace: false, cookies: cookies.iter().collect(), storage: None };
    serde_json::to_string(&body).ok()
}

pub(crate) use manifold_view_protocol::host_env::JAR_PULL_TIMEOUT;

/// A pulled top frame's storage, kept with the key (jar, generation) of the host that sent it (plan D4), in that jar
/// (`Jar::carries`).
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct StorageCarry {
    pub(crate) key: crate::jar::ProfileKey,
    pub(crate) body: StorageBody,
}

/// Sizes only: the body is page data (session tokens among them), never logged.
impl std::fmt::Debug for StorageCarry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StorageCarry").field("key", &self.key).field("bytes", &self.body.payload_bytes()).finish()
    }
}

/// What a pull a swap or sleep waits on leaves to carry: its storage, without `local` and `indexed` for a sleep
/// (`sleeping`: a sleep is pending and no swap is in flight). A reply with no storage leaves nothing. A periodic pull
/// already pending when a swap starts is not stacked (`App::pull_cookies`); its reply is stashed, then the swap asks
/// again deep and that reply replaces it (`App::on_pulled`, y1).
pub(crate) fn stash(
    host_key: crate::jar::ProfileKey,
    body: Option<StorageBody>,
    sleeping: bool,
) -> Option<StorageCarry> {
    let mut body = body?;
    if sleeping {
        body.drop_kept();
    }
    Some(StorageCarry { key: host_key, body })
}

/// The storage a landing host on `landing` is seeded with: the carry's, only if it came from a host of the same jar and
/// generation (a jar switch, Switch Jar Now, Clear Site Data and turning a jar ephemeral all change the key). Whatever
/// the folder's seed, it lands whole: a swap's carry was read from the engine the user just left, so it is newer than
/// the landing folder's copy even when other tabs share that folder (q2: a Discord sign-in was lost to a shared
/// WebView2 folder), and a sleep's carry holds no `local` or `indexed` (`stash`).
pub(crate) fn seed_storage(carry: Option<StorageCarry>, landing: crate::jar::ProfileKey) -> Option<StorageBody> {
    carry.filter(|carry| carry.key == landing).map(|carry| carry.body)
}

/// The longest a jar a pull changed waits for its pull round to end before it is saved anyway (`flush_dirty_jars`).
pub(crate) const JAR_FLUSH_AFTER: std::time::Duration = std::time::Duration::from_secs(2);

/// A tab whose last `MAX_SILENT_PULLS` pulls all went unanswered is given up on: its host cannot answer (a CDP error),
/// so it is no longer asked and nothing waits on it.
const MAX_SILENT_PULLS: u8 = 3;

/// A `Pull` in flight: when it was sent, and whether it was `deep` (a swap's, which also reads IndexedDB).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PullOut {
    pub at: std::time::Instant,
    pub deep: bool,
}

/// Records a new `Pull` to `id` (`deep` or not) and returns whether to send it: not while one is pending, and not
/// once the host has stayed silent `MAX_SILENT_PULLS` times in a row (`silent` counts the unanswered ones; a reply
/// resets it).
pub(crate) fn start_pull(
    pulls: &mut HashMap<NodeId, PullOut>,
    silent: &mut HashMap<NodeId, u8>,
    id: NodeId,
    now: std::time::Instant,
    deep: bool,
) -> bool {
    if silent.get(&id).is_some_and(|n| *n >= MAX_SILENT_PULLS) || pull_pending(pulls, id, now) {
        return false;
    }
    if pulls.contains_key(&id) {
        // The previous pull timed out unanswered.
        let n = silent.entry(id).or_default();
        *n += 1;
        if *n >= MAX_SILENT_PULLS {
            pulls.remove(&id);
            return false;
        }
    }
    pulls.insert(id, PullOut { at: now, deep });
    true
}

/// Whether `id` has a `Pull` sent less than `JAR_PULL_TIMEOUT` ago and not yet answered.
pub(crate) fn pull_pending(pulls: &HashMap<NodeId, PullOut>, id: NodeId, now: std::time::Instant) -> bool {
    pulls.get(&id).is_some_and(|sent| now.saturating_duration_since(sent.at) < JAR_PULL_TIMEOUT)
}

/// A host's `Pulled` body, parsed once. `None` when it does not parse (logged against `who`, the tab or jar it came
/// from): all or nothing, never per cookie, since a cookie missing from a pull is a logout (`jar::Jar::merge`), so
/// skipping one that doesn't parse would delete a live login. Logged as the reason this host's logins stop reaching
/// its jar.
pub(crate) fn parse_pulled(who: impl std::fmt::Display, json: &str) -> Option<PulledBody<crate::jar::Cookie>> {
    match crate::jar::pulled_from_json(json) {
        Ok(body) => Some(body),
        Err(err) => {
            eprintln!("jar: a cookie dump for {who} didn't parse ({err}); the jar is not updated");
            None
        }
    }
}

impl App {
    /// Folds tab `tab_id`'s cookie dump into the jar its host was spawned with (`merge_pull`, through the host's own
    /// binding, `ViewTab::jar`). `false` for a tab with no binding (closed, replaced since it was asked, or never
    /// landed), and whatever `merge_pull` drops.
    pub(crate) fn apply_pulled_cookies(&mut self, tab_id: NodeId, cookies: Vec<crate::jar::Cookie>) -> bool {
        let Some(mut host) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()).and_then(|t| t.tab.jar.take())
        else {
            return false;
        };
        let changed = self.merge_pull(&mut host, cookies) == Some(true);
        if let Some(t) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()) {
            t.tab.jar = Some(host);
        }
        changed
    }

    /// Merges one cookie dump into `host`'s jar against what `host` is believed to hold (`jar::Jar::merge`), and marks
    /// that jar dirty when it changed (`flush_dirty_jars` saves it) (spec: "Its pulls merge into that jar and save only
    /// that jar's file"). `Some(changed)` once the dump is in the jar; `None` for a named jar deleted while the host
    /// ran, or a host on an older generation than its jar's (a Clear Site Data or Make Ephemeral since it spawned): it
    /// holds the old data, which must not refill the jar. That one check covers running hosts and a host's last pull
    /// alike.
    pub(crate) fn merge_pull(
        &mut self,
        host: &mut crate::jar::HostJar,
        pulled: Vec<crate::jar::Cookie>,
    ) -> Option<bool> {
        let key = host.key.jar;
        if host.key.gen < self.cookies.site.gens.current(key) {
            return None;
        }
        if !self.jar_exists(key) {
            return None;
        }
        self.ensure_jar_loaded(key);
        let jar = self.cookies.jars.get_mut(&key)?;
        let changed = jar.merge(pulled, &mut host.cookies);
        if changed {
            // Saved once the round's other replies are in (`flush_dirty_jars`): fifteen tabs that saw one rotating
            // cookie write the file once, not fifteen times.
            self.cookies.jar_dirty.entry(key).or_insert_with(std::time::Instant::now);
        }
        Some(changed)
    }

    /// Saves each dirty jar (`jar_dirty`) once its pull round is over, or once it has waited `JAR_FLUSH_AFTER`;
    /// `None` (quit) saves every one. The round is over when no tab has a pull pending (`pull_pending`): one that
    /// timed out unanswered keeps its `jar_pulls` entry until that tab's next pull, so emptiness is not the test. A
    /// named jar deleted meanwhile is skipped, as `apply_pulled_cookies` skips one.
    pub(crate) fn flush_dirty_jars(&mut self, now: Option<std::time::Instant>) {
        if self.cookies.jar_dirty.is_empty() {
            return;
        }
        let round_over = now
            .is_none_or(|now| !self.cookies.jar_pulls.keys().any(|id| pull_pending(&self.cookies.jar_pulls, *id, now)));
        let due: Vec<crate::store::model::NodeId> = self
            .cookies
            .jar_dirty
            .iter()
            .filter(|(_, since)| {
                round_over || now.is_some_and(|now| now.saturating_duration_since(**since) >= JAR_FLUSH_AFTER)
            })
            .map(|(key, _)| *key)
            .collect();
        for key in due {
            if !self.jar_exists(key) {
                self.cookies.jar_dirty.remove(&key);
                continue;
            }
            self.save_jar(key);
        }
    }

    /// Asks one jar engine's tab (`Tag::Jars`) for its cookies; the answer arrives as `ViewToHost::Pulled`. `deep`
    /// also reads IndexedDB (a swap's pull). Best effort: a host may never answer, so nothing waits on it, and a pull
    /// still pending (under `JAR_PULL_TIMEOUT`) is not stacked.
    pub(crate) fn pull_cookies(&mut self, id: NodeId, deep: bool) {
        let Some(node) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { return };
        if node.tab.kind.has(crate::caps::Tag::Jars)
            && start_pull(
                &mut self.cookies.jar_pulls,
                &mut self.cookies.jar_silent,
                id,
                std::time::Instant::now(),
                deep,
            )
        {
            node.tab.send(&HostToView::Pull { last: false, deep });
        }
    }

    /// Parks `held` until tab `id`'s pending `Pulled` reply (or `COOKIE_HOLD`), so the host is not dropped before its
    /// last cookies arrive. Hands it back when no pull is pending: act on it now.
    pub(crate) fn hold_for_cookies(&mut self, id: NodeId, held: Held) -> Option<Held> {
        let now = std::time::Instant::now();
        if !pull_pending(&self.cookies.jar_pulls, id, now) {
            return Some(held);
        }
        // The latest request wins: a second hold (a sleep then a swap) cancels the first, which may be stale.
        if let Some((_, old)) = self.cookies.cookie_holds.remove(&id) {
            self.cancel_held(id, old);
        }
        self.cookies.cookie_holds.insert(id, (now + COOKIE_HOLD, held));
        None
    }

    /// Drops a held answer without acting on it, leaving no half-started request behind: a cancelled sleep's pending
    /// entry goes too (else its timeout would sleep the tab anyway). A swap's `swap_target` was already taken when its
    /// snapshot arrived, so there is nothing to undo.
    fn cancel_held(&mut self, id: NodeId, held: Held) {
        if let Held::PageState(_) = held {
            self.scoped.pending_sleeps.remove(&id);
        }
    }

    /// A `Pulled` reply from tab `id`'s host: its cookies go to the jar, and its storage is stashed when a swap or
    /// sleep waits on it, before the hold is released (whose `finish_swap` or `finish_sleep` hands the stash on,
    /// D4). A swap answered by a pull that was not deep (a periodic one already pending when it started, which
    /// `pull_cookies` does not stack on) asks again deep and keeps holding the old host, so its carry has IndexedDB,
    /// and storage too when that pull's read ran out (y1).
    pub(crate) fn on_pulled(&mut self, id: NodeId, json: &str) {
        let answered = self.cookies.jar_pulls.remove(&id);
        self.cookies.jar_silent.remove(&id);
        if let Some(body) = parse_pulled(format_args!("tab {id}"), json) {
            self.stash_pulled(id, body.storage);
            self.apply_pulled_cookies(id, body.cookies);
        }
        if self.swap_in_flight(id).is_some() && answered.is_some_and(|pull| !pull.deep) {
            self.pull_cookies(id, true);
            let now = std::time::Instant::now();
            if pull_pending(&self.cookies.jar_pulls, id, now) {
                if let Some((until, _)) = self.cookies.cookie_holds.get_mut(&id) {
                    *until = now + COOKIE_HOLD;
                }
                return;
            }
        }
        self.release_cookie_hold(id);
    }

    /// Keeps `storage` for tab `id`'s next landing if a swap or sleep is in flight (D4). A reply without storage never
    /// replaces an entry, and one without `indexed` never replaces an entry that has it: the periodic pull can answer
    /// inside a swap after the swap's own reply.
    fn stash_pulled(&mut self, id: NodeId, storage: Option<StorageBody>) {
        let swapping = self.swap_in_flight(id).is_some();
        let sleeping = self.scoped.pending_sleeps.contains_key(&id);
        if !swapping && !sleeping {
            return;
        }
        let Some(key) = self.nodes.get(&id).and_then(|n| n.as_tab()).and_then(|t| t.tab.jar.as_ref()).map(|j| j.key)
        else {
            return;
        };
        if swapping {
            let deep_kept =
                self.cookies.jars.values().any(|jar| jar.carries.get(&id).is_some_and(|c| c.body.indexed.is_some()));
            if deep_kept && storage.as_ref().is_some_and(|body| body.indexed.is_none()) {
                return;
            }
        }
        if let Some(carry) = stash(key, storage, sleeping && !swapping) {
            self.put_carry(id, carry);
        }
    }

    /// Keeps `carry` for tab `id`'s next landing in the jar it came from, replacing any it had in any jar, and marks
    /// that jar to be saved (`flush_dirty_jars`).
    pub(crate) fn put_carry(&mut self, id: NodeId, carry: StorageCarry) {
        self.drop_carry(id);
        let jar = carry.key.jar;
        self.ensure_jar_loaded(jar);
        if let Some(stored) = self.cookies.jars.get_mut(&jar) {
            stored.carries.insert(id, carry);
            self.cookies.jar_dirty.entry(jar).or_insert_with(std::time::Instant::now);
        }
    }

    /// Takes tab `id`'s carry for `spawn`, from the jar it lands on as things are now (`spawn_key`): a carry left in
    /// another jar would not seed it anyway (`seed_storage`).
    pub(crate) fn take_carry_for(&mut self, spawn: &TabSpawn) -> Option<StorageCarry> {
        let jar = self.spawn_key(spawn).0?.jar;
        let carry = self.cookies.jars.get_mut(&jar)?.carries.remove(&spawn.id)?;
        self.cookies.jar_dirty.entry(jar).or_insert_with(std::time::Instant::now);
        Some(carry)
    }

    /// The carry of a swap that ends live tab `spawn.id`'s host: its stash (`take_carry_for`), with whatever the host
    /// never reported (a page too busy to answer, a silent or crashed host) marked unread, so the landing says it
    /// stayed behind (`StorageBody::left_toast`). `None` when there was nothing to read: an old engine without jars,
    /// or a tab whose url is not http(s). An error page at an http(s) url, or a page barred from its storage, counts
    /// as unread too: a reply without storage does not say why. Call it before the old node is dropped.
    pub(crate) fn take_swap_carry(&mut self, spawn: &TabSpawn) -> Option<StorageCarry> {
        let mut carry = self.take_carry_for(spawn).or_else(|| {
            let tab = self.nodes.get(&spawn.id)?.as_tab()?;
            let key = tab.tab.jar.as_ref().filter(|_| tab.tab.kind.has(crate::caps::Tag::Jars))?.key;
            let origin = crate::url_parts::UrlParts::parse(&tab.url).origin()?;
            let http = origin.starts_with("http://") || origin.starts_with("https://");
            http.then(|| StorageCarry { key, body: StorageBody::unread(origin) })
        })?;
        carry.body.require_indexed();
        Some(carry)
    }

    /// Drops tab `id`'s carry from every loaded jar. One in a jar not loaded stays in its file until the tab lands on
    /// that jar again (PARKED "A closed tab's carry stays in an unloaded jar's file").
    pub(crate) fn drop_carry(&mut self, id: NodeId) {
        for (jar, stored) in &mut self.cookies.jars {
            if stored.carries.remove(&id).is_some() {
                self.cookies.jar_dirty.entry(*jar).or_insert_with(std::time::Instant::now);
            }
        }
    }

    /// Forgets everything cookie-related about tab `id`'s host (it closed, or a new host replaces it): its pull
    /// bookkeeping and any held answer, which is cancelled, not run against whatever host
    /// comes next.
    pub(crate) fn clear_cookie_state(&mut self, id: NodeId) {
        if let Some((_, held)) = self.cookies.forget(id) {
            self.cancel_held(id, held);
        }
    }

    /// A new host for tab `id` landed (`handle_tab_spawn_result`): forgets the old host's cookie state, then seeds a
    /// jar engine with its jar as it is now and binds the host to it (`ViewTab::jar`). Sent before anything else,
    /// as the host waits for it (`ENV_AWAIT_COOKIES`; a CEF browser waits from its `OpenBrowser`), so a jar engine
    /// with no jar still gets an empty seed. A Clear Site Data during the spawn leaves this host on the old generation
    /// (its key was read when the spawn started): its pulls are dropped and it switches when out of sight.
    ///
    /// A persistent profile's host seeds as its claim decided (`site_data::Seed`): only the first host on a folder
    /// that is new or marked synced replaces its cookies (a new folder holds nothing the jar lacks). Any other gets
    /// `replace: false` and is pulled at once, so cookies the folder holds newer than the jar (a crash, a lost last
    /// pull) stay and reach the jar. The first host on an existing, unmarked folder and a joiner's respawn send the
    /// jar, of which the host adds only what the folder lacks; a joiner otherwise sends nothing.
    /// Its baseline is what it was sent, so a cookie the folder lacks is no delete in the first pull.
    ///
    /// A swap from engine `from` names the databases that stayed there (`StorageBody::left_toast`), or says the storage
    /// was never read: every carried one when this landing does not write them (an engine without jars). A carry for
    /// another jar or generation names none: its data was not meant for this one.
    pub(crate) fn seed_landed_host(
        &mut self,
        id: NodeId,
        key: Option<crate::jar::ProfileKey>,
        landing: (&SpawnPurpose, Option<ViewKind>),
        storage: Option<StorageCarry>,
        tab: &mut process_manager::ViewTab,
    ) {
        use process_manager::site_data::Seed;
        let (purpose, from) = landing;
        self.clear_cookie_state(id);
        let seed = tab.lease.as_ref().map_or(Seed::Replace, |lease| lease.seed);
        let replace = seed == Seed::Replace;
        let own = storage.as_ref().filter(|carry| key == Some(carry.key));
        let written = tab.kind.has(crate::caps::Tag::Jars);
        if let Some(toast) = from.zip(own).and_then(|(from, carry)| carry.body.left_toast(view_label(from), written)) {
            self.queue_toast(toast);
        }
        let jar = key.and_then(|key| self.cookies.jars.get(&key.jar)).map_or(&[][..], |jar| jar.cookies.as_slice());
        let cookies = if seed != Seed::Join || matches!(purpose, SpawnPurpose::Respawn) { jar } else { &[] };
        let seeded = if tab.kind.has(crate::caps::Tag::Jars) {
            let storage = key.and_then(|key| seed_storage(storage, key));
            eprintln!(
                "jar: seed {seed:?} cookies={} storage={}",
                cookies.len(),
                storage.as_ref().map_or(0, StorageBody::payload_bytes)
            );
            let body = SeedBody { replace, cookies: cookies.iter().collect(), storage };
            tab.send(&HostToView::Seed(
                serde_json::to_string(&body).unwrap_or_else(|_| r#"{"replace":false,"cookies":[]}"#.to_owned()),
            ));
            if !replace
                && start_pull(
                    &mut self.cookies.jar_pulls,
                    &mut self.cookies.jar_silent,
                    id,
                    std::time::Instant::now(),
                    false,
                )
            {
                tab.send(&HostToView::Pull { last: false, deep: false });
            }
            crate::jar::TabCookies::seeded(cookies)
        } else {
            crate::jar::TabCookies::default()
        };
        tab.jar = key.map(|key| crate::jar::HostJar { key, cookies: seeded, tab: id });
    }

    /// Acts on what `hold_for_cookies` parked for `id`, if anything.
    pub(crate) fn release_cookie_hold(&mut self, id: NodeId) {
        if let Some((_, held)) = self.cookies.cookie_holds.remove(&id) {
            self.run_held(id, held);
        }
    }

    /// Acts on every hold whose deadline has passed (a host that never answered its pull).
    pub(crate) fn release_expired_cookie_holds(&mut self) {
        let now = std::time::Instant::now();
        let due: Vec<NodeId> =
            self.cookies.cookie_holds.iter().filter(|(_, (t, _))| *t <= now).map(|(id, _)| *id).collect();
        for id in due {
            self.release_cookie_hold(id);
        }
    }

    pub(crate) fn run_held(&mut self, id: NodeId, held: Held) {
        match held {
            Held::PageState(state) => self.finish_sleep(id, state),
            Held::Snapshot(target) => self.finish_swap(id, target),
        }
    }

    /// Asks every live WebView2 and CEF tab for its cookies.
    pub(crate) fn jar_pull_all(&mut self) {
        self.cookies.jar_pulls.retain(|id, _| self.nodes.contains_key(id));
        // Not a tab whose engine stopped reading: its reply cannot come, and the final pull would wait on it.
        let now = std::time::Instant::now();
        let ids: Vec<NodeId> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.as_tab().is_some_and(|t| !t.tab.is_unresponsive(now)))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.pull_cookies(id, false);
        }
    }

    /// Merges ended hosts' last pulls (`process_manager::Ended`) into their jars, as `merge_pull` does a running
    /// host's: one from before a Clear Site Data is dropped by its generation; then releases each host's profile lease.
    /// `about_to_wait` passes the reapers that finished, quit every one.
    ///
    /// A folder whose last host's last pull is now in the jar, with the jar written to its file, holds nothing the jar
    /// lacks: it is marked synced (`SiteData::mark_synced`), so the next first host replaces its cookies with the
    /// jar's (as does the first host on a folder that is new). A host that ended unanswered, a dropped pull or a jar
    /// not written leaves no mark, and the next first host merges; so does one host of several ending together on a
    /// folder, since a sibling may have set cookies after the answer's dump.
    pub(crate) fn apply_done(&mut self, done: Vec<crate::process_manager::Ended>) {
        let mut synced = std::collections::HashMap::new();
        for crate::process_manager::Ended { last, lease } in done {
            let merged = last
                .and_then(|(mut host, json)| {
                    let body = parse_pulled(format_args!("jar {}", host.key.jar), &json)?;
                    self.carry_at_quit(&host, body.storage);
                    self.merge_pull(&mut host, body.cookies)
                })
                .is_some();
            if let Some(lease) = lease {
                *synced.entry(lease.id()).or_insert(true) &= merged;
            }
            // Only now may a spawn find the profile idle and seed from the jar, which holds the last pull.
        }
        let mut saved = std::collections::HashMap::new();
        for id in synced.into_iter().filter_map(|(id, all)| all.then_some(id)) {
            if *saved.entry(id.key.jar).or_insert_with(|| self.save_jar(id.key.jar)) {
                self.cookies.site.mark_synced(id);
            }
        }
    }

    /// A quit is every tab going to sleep: the last pull of a host whose tab's card is still live but whose host has
    /// ended (only `end_all_hosts` leaves one so) is kept as that tab's sleep would keep it, without `local`, so the
    /// tab restored asleep wakes with its sessionStorage. A host that ended any other way left its card asleep,
    /// closed or on a new host, whose own pulls carry what it needs.
    fn carry_at_quit(&mut self, host: &crate::jar::HostJar, storage: Option<StorageBody>) {
        let quitting = self.nodes.get(&host.tab).and_then(|n| n.as_tab()).is_some_and(|t| t.tab.has_ended());
        if let Some(carry) = stash(host.key, storage, true).filter(|_| quitting) {
            self.put_carry(host.tab, carry);
        }
    }

    /// What a stale-profile sweep reads (`process_manager::site_data::sweep`): `None` without a site-data root, or when
    /// this launch may not know every jar (`may_prune`).
    pub(crate) fn build_sweep(&self) -> Option<crate::process_manager::site_data::SweepInput> {
        let root = self.cookies.site.root.clone().filter(|_| self.may_prune())?;
        let live = std::sync::Arc::clone(&self.cookies.site.leases);
        let taken = live.lock().unwrap_or_else(|e| e.into_inner()).taken;
        Some(crate::process_manager::site_data::SweepInput {
            root,
            base_keep: self.backing_keep(None),
            named_dir: crate::session::named_sessions_dir(),
            gens: self.cookies.site.gens.clone(),
            live,
            taken,
        })
    }

    /// Sweeps stale profile folders on a thread: after restore, a batch of ended hosts, a released jar and a Clear
    /// Site Data. Two at once are safe (`remove_if_stale` checks under the registry lock).
    pub(crate) fn request_site_sweep(&self) {
        if let Some(input) = self.build_sweep() {
            crate::process_manager::site_data::start_sweep(input);
        }
    }

    /// Ends every live tab's host at once (`ViewTab::end`): quit, whose reapers then pull and exit in parallel.
    pub(crate) fn end_all_hosts(&mut self) {
        for node in self.nodes.values_mut() {
            if let Some(tab) = node.as_tab_mut() {
                tab.tab.end();
            }
        }
    }
}

#[cfg(test)]
mod tests;
