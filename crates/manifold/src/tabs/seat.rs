//! Seating spawns on persistent profiles (spec "One folder per jar generation"; plan D5, D8): the first host
//! of an idle profile seeds it from the jar (replacing or merging, `site_data::Seed`); spawns that arrive before it has
//! (`Seeded`) wait, then join it; a spawn onto a profile whose last host is still ending waits for it to end, then is
//! its first.

use super::*;
use crate::jar::ProfileKey;
use crate::process_manager::site_data::{Claim, PersistentProfile, ProfileId};
use std::collections::VecDeque;

/// One persistent profile's seating while its first host has not seeded, or while its spawns wait for an ending
/// host (`first: None`).
pub(crate) struct Seating {
    pub(crate) first: Option<NodeId>,
    /// Deferred spawns, oldest first. A waiter holds no lease and has not launched; it is still in flight.
    pub(crate) waiting: VecDeque<TabSpawn>,
}

impl App {
    /// Seats `spawn` (jar resolve, then `seat_for`) and launches it unless it was deferred.
    pub(crate) fn seat_and_launch(&mut self, spawn: TabSpawn) {
        let (key, ephemeral) = self.spawn_key(&spawn);
        if let Some((spawn, profile)) = self.seat_for(spawn, key, ephemeral) {
            self.launch(spawn, key, profile);
        }
    }

    /// `Some` to launch now, with its profile (`None`: throwaway); `None` when deferred onto `Seating::waiting`. A
    /// profile that already has a `Seating` defers without a claim; otherwise `SiteData::claim` decides and takes the
    /// lease.
    pub(crate) fn seat_for(
        &mut self,
        spawn: TabSpawn,
        key: Option<ProfileKey>,
        ephemeral: bool,
    ) -> Option<(TabSpawn, Option<PersistentProfile>)> {
        let persistent = self.cookies.site.persists(spawn.kind, key, ephemeral);
        if let Some(seating) = persistent.and_then(|id| self.spawns.seating.get_mut(&id)) {
            seating.waiting.push_back(spawn);
            return None;
        }
        match (self.cookies.site.claim(spawn.kind, key, ephemeral), persistent) {
            (Claim::Seat(profile), Some(id)) => {
                if profile.lease.seed != crate::process_manager::site_data::Seed::Join {
                    self.spawns.seating.insert(id, Seating { first: Some(spawn.id), waiting: VecDeque::new() });
                }
                Some((spawn, Some(profile)))
            }
            (Claim::Defer, Some(id)) => {
                let seating =
                    self.spawns.seating.entry(id).or_insert(Seating { first: None, waiting: VecDeque::new() });
                seating.waiting.push_back(spawn);
                None
            }
            // `claim` seats or defers only a persistent key.
            _ => Some((spawn, None)),
        }
    }

    /// Tab `tab`'s host reported `Seeded`. A profile's first host seeding ends its deferral: each waiter is seated
    /// again, in order, and with the first running it joins.
    pub(crate) fn on_seeded(&mut self, tab: NodeId) {
        let Some(id) = self.spawns.seating.iter().find(|(_, s)| s.first == Some(tab)).map(|(id, _)| *id) else {
            return;
        };
        let Some(seating) = self.spawns.seating.remove(&id) else { return };
        for spawn in seating.waiting {
            self.seat_and_launch(spawn);
        }
    }

    /// `about_to_wait`, after the ended hosts' results are applied: a first that ended before seeding is forgotten,
    /// and a profile with no first and no running host gets its oldest waiter as its first (a waiter whose jar was
    /// cleared meanwhile is seated on the new generation instead). A `Seating` left with neither goes.
    pub(crate) fn seat_sweep(&mut self) {
        let ids: Vec<ProfileId> = self.spawns.seating.keys().copied().collect();
        for id in ids {
            let (running, _) = self.cookies.site.live(id);
            let Some(seating) = self.spawns.seating.get_mut(&id) else { continue };
            if running == 0 {
                seating.first = None;
            }
            if seating.first.is_some() || running > 0 {
                continue;
            }
            let Some(spawn) = seating.waiting.pop_front() else {
                self.spawns.seating.remove(&id);
                continue;
            };
            let (now, ephemeral) = self.spawn_key(&spawn);
            if now != Some(id.key) {
                if let Some((spawn, profile)) = self.seat_for(spawn, now, ephemeral) {
                    self.launch(spawn, now, profile);
                }
                continue;
            }
            // The sweep owns this `Seating`, so it claims directly. `Defer`: the profile is ending again.
            match self.cookies.site.claim(spawn.kind, now, ephemeral) {
                Claim::Seat(profile) => {
                    if let Some(seating) = self.spawns.seating.get_mut(&id) {
                        seating.first = Some(spawn.id);
                    }
                    self.launch(spawn, now, Some(profile));
                }
                Claim::Defer => {
                    if let Some(seating) = self.spawns.seating.get_mut(&id) {
                        seating.waiting.push_front(spawn);
                    }
                }
                // Only persistent spawns are deferred.
                Claim::Throwaway => self.launch(spawn, now, None),
            }
        }
    }

    /// Tab `tab` is gone for good (`forget_id`): a deferred spawn of it is dropped and no longer in flight. Whether one
    /// was.
    pub(crate) fn drop_waiting_joiner(&mut self, tab: NodeId) -> bool {
        let found = self.spawns.seating.values_mut().find_map(|seating| {
            let at = seating.waiting.iter().position(|w| w.id == tab)?;
            seating.waiting.remove(at)
        });
        if found.is_none() {
            return false;
        }
        self.spawns.spawning.remove(&tab);
        // It never lands, so what waited for that would apply to the tab's next spawn.
        self.spawns.remote_in_flight.remove(&tab);
        self.spawns.wakes_in_flight.remove(&tab);
        self.spawns.count_down(1);
        true
    }
}

#[cfg(test)]
mod tests;
