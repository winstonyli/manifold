//! Ending a view host: `ViewTab`'s drop and the reaper that waits for the host to exit.

use super::*;

impl Drop for ViewTab {
    fn drop(&mut self) {
        // Read before `shutdown`, after which a writer never reads as unresponsive.
        let stuck = self.writer.is_unresponsive(std::time::Instant::now());
        self.writer.shutdown();
        let Some(child) = self.child.take() else { return };
        let (cache_dir, slot) = (self.cache_dir.take(), self.profile_slot.take());
        if self.kind.desc().link == HostLink::Tcp {
            // Off the UI thread: a TCP host gets up to 3 s to exit on its own,
            // and dropping a session of N of them on that thread would freeze the window for 3N s.
            // It has no frame file (frames arrive over TCP) and no cache dir.
            // A writer stuck on its socket stays blocked until the Linux side dies: closing the
            // socket on this side does not unblock a send on Windows (measured, wave 3b).
            let kind = self.kind;
            match std::thread::Builder::new().spawn(move || reap_host(kind, child)) {
                Ok(reaper) => CACHE_REMOVALS.lock().unwrap_or_else(|e| e.into_inner()).push(reaper),
                // Out of threads: the host got `Shutdown` and exits on its own; this is a drop, it cannot panic.
                Err(e) => eprintln!("couldn't start the {} host reaper: {e}", kind.desc().label),
            }
            return;
        }
        // The queue and `Shutdown` get until `SHUTDOWN_FLUSH` after the first `shutdown` to go out.
        // A stuck engine is not waited for: the kill below breaks its pipe, which ends the blocked
        // write too (measured: about 0.2 ms after the engine's end closes).
        if !stuck {
            self.writer.wait_finished(view_io::SHUTDOWN_FLUSH);
        }
        // A local host is killed at once, so this stays inline. Each spawn names its frame files by a fresh
        // `socket_id`, so a late delete could no longer take a successor's file (Windows deletes a file even
        // while another process maps it, measured); Task 6 of the page-asks phase-1 plan moves this off the UI thread.
        reap_host(self.kind, child);
        // The host has exited, so its frame file is no longer mapped by it; ours is dropped first.
        self.frame_map.clear();
        manifold_view_protocol::remove_frame_file(&self.socket_id);
        // The profile slot is freed after the folder's deletion is tried.
        if let Some(dir) = cache_dir {
            remove_cache_dir(dir, slot);
        }
    }
}

/// Waits for a view host to exit after `Shutdown`, killing it if needed.
fn reap_host(kind: ViewKind, mut child: Child) {
    if kind.desc().link == HostLink::Tcp {
        // For a TCP host behind a launcher (the WSL2 case: `child` is only the Windows-side
        // `wsl.exe` relay — force-killing it immediately (the
        // local-engine path below) does NOT terminate the actual
        // Linux-side process tree (fish/bash/xvfb-run/Xvfb/
        // manifold-view-webkitgtk), which WSL2 keeps running independently
        // of any Windows-side process state: a killed
        // relay leaves that whole tree orphaned and running
        // indefinitely, invisible to any further Windows-side cleanup.
        // The graceful `Shutdown` queued above (the writer sends it before the reaper gives up) already makes
        // manifold-view-webkitgtk return from `main()` on its own, which
        // cascades correctly on the Linux side (xvfb-run's own EXIT
        // trap kills its Xvfb child once its wrapped command exits, and
        // so on up through bash/fish to `wsl.exe` itself returning) —
        // and leaves zero orphaned processes. So wait
        // for that natural exit first, bounded in case the message
        // never lands (network hiccup, or the process was already
        // wedged for some unrelated reason), and only fall back to a
        // force-kill — with its known orphan risk — if it doesn't
        // happen in time.
        for _ in 0..30 {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}
