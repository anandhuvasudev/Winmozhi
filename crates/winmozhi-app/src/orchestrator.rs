use crossbeam_channel::{bounded, select, unbounded, Receiver, RecvTimeoutError, Sender, TrySendError};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::Duration;
use winmozhi_core::{
    FmlConverter, HybridTransliterationEngine, LearnedStore, LocalPreferences, SimpleMozhiParser,
};
use winmozhi_hooks::{get_foreground_process_name, HookEvent, KeyboardHookService};
use winmozhi_popup::{PopupCommand, PopupController, PopupEvent};

struct SharedState {
    epoch: u64,
    sync_manglish: String,
    generation: u64,
    displayed_manglish: String,
    suggestions: Vec<String>,
    selected_index: usize,
    user_moved_selection: bool,
}

// Single-producer, one-slot mailbox: superseded jobs may be dropped, but
// the most recent job is retained. Never block a keyboard-event producer.
struct LatestSender<T> {
    tx: Sender<T>,
    eviction_rx: Receiver<T>,
}
impl<T> LatestSender<T> {
    fn channel() -> (Self, Receiver<T>) {
        let (tx, rx) = bounded(1);
        (Self { tx, eviction_rx: rx.clone() }, rx)
    }
    fn send_latest(&self, mut value: T) {
        loop {
            match self.tx.try_send(value) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(new_value)) => {
                    value = new_value;
                    // The worker might already have consumed the older value.
                    let _ = self.eviction_rx.try_recv();
                }
            }
        }
    }
}

struct OnlineJob {
    gen_id: u64,
    word: String,
    instant: Vec<String>,
}

pub struct AppOrchestrator {
    engine: Arc<HybridTransliterationEngine>,
    hook: Arc<KeyboardHookService>,
    popup: Arc<PopupController>,
    prefs: Arc<RwLock<LocalPreferences>>,
    state: Arc<Mutex<SharedState>>,
    debounce_tx: LatestSender<(u64, u64, String)>,
    online_tx: LatestSender<OnlineJob>,
    db_tx: Sender<(String, String, bool)>,
}

impl AppOrchestrator {
    pub fn start<F>(
        engine: Arc<HybridTransliterationEngine>,
        learned_store: Arc<LearnedStore>,
        hook: Arc<KeyboardHookService>,
        popup: Arc<PopupController>,
        prefs: Arc<RwLock<LocalPreferences>>,
        on_hook_state_changed: F,
    ) -> Arc<Self>
    where
        F: Fn(bool) + Send + Sync + 'static,
    {
        let (debounce_tx, debounce_rx) = LatestSender::<(u64, u64, String)>::channel();
        let (online_tx, online_rx) = LatestSender::<OnlineJob>::channel();
        // Committed words are not speculative jobs: preserve every learning event.
        let (db_tx, db_rx) = unbounded::<(String, String, bool)>();

        let orch = Arc::new(Self {
            engine,
            hook,
            popup,
            prefs,
            state: Arc::new(Mutex::new(SharedState {
                epoch: 0,
                sync_manglish: String::new(),
                generation: 0,
                displayed_manglish: String::new(),
                suggestions: Vec::new(),
                selected_index: 0,
                user_moved_selection: false,
            })),
            debounce_tx,
            online_tx,
            db_tx,
        });

        // 1. Persistent DB writer thread (no thread::spawn per Spacebar)
        thread::Builder::new()
            .name("winmozhi-db-writer".to_string())
            .spawn(move || {
                while let Ok((en, ml, manual_pick)) = db_rx.recv() {
                    let _ = learned_store.record_selection(&en, &ml, manual_pick);
                }
            })
            .expect("Failed to spawn db writer");

        // 2. Dedicated Online HTTP worker (never blocks instant local suggestions)
        let orch_net = Arc::clone(&orch);
        thread::Builder::new()
            .name("winmozhi-online-worker".to_string())
            .spawn(move || {
                let mut pending = online_rx.recv().ok();
                while let Some(mut job) = pending.take() {
                    while let Ok(newer) = online_rx.try_recv() {
                        job = newer;
                    }

                    match online_rx.recv_timeout(Duration::from_millis(140)) {
                        Ok(newer) => {
                            pending = Some(newer);
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {}
                    }

                    if !orch_net.is_generation_current(job.gen_id)
                        || !orch_net.prefs.read().map(|p| p.is_online_engine_enabled).unwrap_or(false)
                    {
                        pending = online_rx.recv().ok();
                        continue;
                    }

                    let online = orch_net.engine.get_online_suggestions(&job.word);
                    if !online.is_empty() && orch_net.is_generation_current(job.gen_id)
                        && orch_net.prefs.read().map(|p| p.is_online_engine_enabled).unwrap_or(false)
                    {
                        let merged = HybridTransliterationEngine::merge_suggestions(
                            &job.instant,
                            &online,
                            &job.word,
                        );
                        orch_net.apply_suggestions(job.gen_id, &job.word, merged, true);
                    }

                    pending = online_rx.recv().ok();
                }
            })
            .expect("Failed to spawn online worker");

        // 3. Local debouncer thread, including on-demand verification of resumed fields.
        let orch_deb = Arc::clone(&orch);
        thread::Builder::new()
            .name("winmozhi-debouncer".to_string())
            .spawn(move || {
                let mut pending = debounce_rx.recv().ok();
                while let Some(mut job) = pending.take() {
                    while let Ok(newer) = debounce_rx.try_recv() {
                        job = newer;
                    }

                    match debounce_rx.recv_timeout(Duration::from_millis(25)) {
                        Ok(newer) => {
                            pending = Some(newer);
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {}
                    }

                    let (gen_id, epoch, word) = job;
                    if !orch_deb.is_generation_current(gen_id) {
                        pending = debounce_rx.recv().ok();
                        continue;
                    }
                    // A verified return to a previously edited field publishes a new word event.
                    if orch_deb.hook.try_resume_context(epoch, &word) {
                        pending = debounce_rx.recv().ok();
                        continue;
                    }
                    if orch_deb.is_generation_current(gen_id) && !word.trim().is_empty() {
                        let instant = orch_deb.engine.get_instant_suggestions(&word);
                        if orch_deb.is_generation_current(gen_id) {
                            orch_deb.apply_suggestions(gen_id, &word, instant.clone(), false);

                            let online_enabled = orch_deb
                                .prefs
                                .read()
                                .map(|p| p.is_online_engine_enabled)
                                .unwrap_or(true);
                            if online_enabled {
                                orch_deb.online_tx.send_latest(OnlineJob {
                                    gen_id,
                                    word,
                                    instant,
                                });
                            }
                        }
                    }

                    pending = debounce_rx.recv().ok();
                }
            })
            .expect("Failed to spawn debouncer thread");

        // 4. Event router thread
        let orch_ev = Arc::clone(&orch);
        thread::Builder::new()
            .name("winmozhi-event-router".to_string())
            .spawn(move || {
                let hook_rx = orch_ev.hook.receiver();
                let popup_rx = orch_ev.popup.event_receiver();

                loop {
                    select! {
                        recv(hook_rx) -> msg => {
                            let Ok(notification) = msg else { break; };
                            let epoch = notification.epoch;
                            let ev = notification.event;
                            if !orch_ev.hook.epoch_is_current(epoch)
                                && !matches!(&ev, HookEvent::StateChanged(_)) {
                                continue;
                            }
                            match ev {
                                HookEvent::WordTyped(word) => orch_ev.on_word_typed(epoch, word, false),
                                HookEvent::WordEdited(word) => orch_ev.on_word_typed(epoch, word, true),
                                HookEvent::InsertRequested(trailing) => orch_ev.insert_selection(epoch, &trailing),
                                HookEvent::SelectionDelta(delta) => orch_ev.move_selection(epoch, delta),
                                HookEvent::StateChanged(enabled) => {
                                    if let Ok(mut p) = orch_ev.prefs.write() {
                                        p.is_hook_enabled = enabled;
                                        let _ = p.save();
                                    }
                                    on_hook_state_changed(enabled);
                                }
                            }
                        }
                        recv(popup_rx) -> msg => {
                            let Ok(ev) = msg else { break; };
                            match ev {
                                PopupEvent::ItemClicked { index: idx, word, epoch, generation } => {
                                    let valid = orch_ev
                                        .state
                                        .lock()
                                        .map(|mut st| {
                                            // An online result may reorder the same generation.
                                            // Select the displayed word, not a now-different row.
                                            let selected = if st.suggestions.get(idx) == Some(&word) {
                                                Some(idx)
                                            } else {
                                                st.suggestions.iter().position(|candidate| candidate == &word)
                                            };
                                            if let Some(selected) = selected {
                                                if st.epoch == epoch && st.generation == generation
                                                    && st.displayed_manglish == st.sync_manglish
                                                    && orch_ev.hook.claim_popup_word(epoch, &st.sync_manglish)
                                                {
                                                    st.selected_index = selected;
                                                    st.user_moved_selection = true;
                                                    return true;
                                                }
                                            }
                                            false
                                        })
                                        .unwrap_or(false);
                                    if valid {
                                        orch_ev.insert_selection(epoch, " ");
                                    }
                                }
                            }
                        }
                    }
                }
            })
            .expect("Failed to spawn event router thread");

        orch
    }

    fn is_generation_current(&self, gen_id: u64) -> bool {
        self.state
            .lock()
            .map(|st| st.generation == gen_id && self.hook.epoch_is_current(st.epoch))
            .unwrap_or(false)
    }

    fn on_word_typed(&self, epoch: u64, word: String, edited: bool) {
        let mut st = self.state.lock().unwrap();
        if !self.hook.epoch_is_current(epoch) { return; }
        // A newer context can arrive before its empty-buffer event is routed.
        // Clear old suggestions/anchors on either path.
        if st.epoch != epoch || word.is_empty() {
            let had_popup = !st.suggestions.is_empty() || !st.displayed_manglish.is_empty();
            st.displayed_manglish.clear();
            st.suggestions.clear();
            st.selected_index = 0;
            self.hook.set_popup_visible(false);
            if had_popup { self.popup.send(PopupCommand::Hide); }
        }
        st.epoch = epoch;
        st.generation = st.generation.wrapping_add(1);
        st.sync_manglish = word.clone();
        st.user_moved_selection = false;
        if !word.trim().is_empty() || (edited && self.hook.has_resume_candidate(epoch)) {
            self.debounce_tx.send_latest((st.generation, epoch, word));
        }
    }

    fn apply_suggestions(
        &self,
        gen_id: u64,
        word: &str,
        suggestions: Vec<String>,
        preserve_selection: bool,
    ) {
        let mut st = self.state.lock().unwrap();
        if st.generation != gen_id || st.sync_manglish != word
            || !self.hook.epoch_is_current(st.epoch) {
            return;
        }

        let prev_item = if preserve_selection && st.selected_index < st.suggestions.len() {
            Some(st.suggestions[st.selected_index].clone())
        } else {
            None
        };

        let restored = prev_item
            .and_then(|item| suggestions.iter().position(|s| s == &item))
            .unwrap_or(0);

        st.displayed_manglish = word.to_string();
        st.suggestions = suggestions;
        st.selected_index = restored;
        let should_show = !st.suggestions.is_empty() && self.hook.show_popup_for(st.epoch, word);
        if should_show {
            self.popup.send(PopupCommand::Show {
                epoch: st.epoch,
                generation: st.generation,
                manglish: word.to_string(),
                suggestions: st.suggestions.clone(),
                selected_index: restored,
            });
        } else {
            self.hook.set_popup_visible(false);
            self.popup.send(PopupCommand::Hide);
        }
    }

    fn move_selection(&self, epoch: u64, delta: i32) {
        let mut st = self.state.lock().unwrap();
        let count = st.suggestions.len();
        if count == 0 || st.epoch != epoch || !self.hook.epoch_is_current(epoch)
            || st.displayed_manglish != st.sync_manglish {
            return;
        }
        let cur = st.selected_index as isize;
        let next = (cur + delta as isize).rem_euclid(count as isize) as usize;
        st.selected_index = next;
        st.user_moved_selection = true;

        if !self.hook.show_popup_for(epoch, &st.displayed_manglish) { return; }
        self.popup.send(PopupCommand::Show {
            epoch,
            generation: st.generation,
            manglish: st.displayed_manglish.clone(),
            suggestions: st.suggestions.clone(),
            selected_index: next,
        });
    }

    fn insert_selection(&self, epoch: u64, trailing_text: &str) {
        let (mut manglish, mut chosen, mut manual_pick) = {
            let mut st = self.state.lock().unwrap();
            if st.epoch != epoch || !self.hook.epoch_is_current(epoch) { return; }
            st.generation = st.generation.wrapping_add(1);
            let manglish = std::mem::take(&mut st.sync_manglish);
            let chosen = if !manglish.is_empty()
                && st.displayed_manglish == manglish
                && st.selected_index < st.suggestions.len()
            {
                Some(st.suggestions[st.selected_index].clone())
            } else {
                None
            };
            let manual_pick = chosen.is_some() && st.user_moved_selection;
            st.displayed_manglish.clear();
            st.suggestions.clear();
            st.selected_index = 0;
            st.user_moved_selection = false;

            self.hook.set_popup_visible(false);
            self.popup.send(PopupCommand::Hide);

            (manglish, chosen, manual_pick)
        };

        if let Some(restored) = self.hook.resume_for_commit(epoch, &manglish) {
            manglish = restored;
            chosen = None;
            manual_pick = false;
        }
        if manglish.trim().is_empty() {
            self.hook.replace_word_if_current(epoch, 0, "", trailing_text);
            return;
        }

        let mut malayalam = chosen.unwrap_or_else(|| {
            self.engine
                .get_instant_suggestions(&manglish)
                .into_iter()
                .next()
                .unwrap_or_else(|| SimpleMozhiParser::parse(&manglish))
        });
        if malayalam.trim().is_empty() {
            malayalam = manglish.clone();
        }

        // Keep the Unicode word for learning, even if legacy font output is enabled.
        let learned_word = malayalam.clone();

        let (fml_enabled, ml_enabled) = self
            .prefs
            .read()
            .map(|p| (p.is_fml_font_mode_enabled, p.is_ml_font_mode_enabled))
            .unwrap_or((false, false));

        if fml_enabled {
            malayalam = FmlConverter::convert_to_fml(&malayalam);
        } else if ml_enabled {
            let proc_name = get_foreground_process_name();
            if proc_name.to_ascii_lowercase().contains("photoshop") {
                malayalam = FmlConverter::convert_to_fml(&malayalam);
            } else {
                malayalam = FmlConverter::convert_to_ml(&malayalam);
            }
        }

        if self.hook.replace_word_if_current(epoch, manglish.chars().count(), &malayalam, trailing_text) {
            // Record only commits that were actually delivered; never learn a cancelled field.
            let _ = self.db_tx.send((manglish, learned_word, manual_pick));
        }
    }
}


#[cfg(test)]
mod mailbox_tests {
    use super::LatestSender;
    #[test]
    fn retains_only_the_latest_suggestion_job() {
        let (tx, rx) = LatestSender::channel();
        for value in 0..1000 { tx.send_latest(value); }
        assert_eq!(rx.try_recv().unwrap(), 999);
        assert!(rx.try_recv().is_err());
    }
}
