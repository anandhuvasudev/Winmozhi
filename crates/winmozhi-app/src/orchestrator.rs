use crossbeam_channel::{select, unbounded, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::Duration;
use winmozhi_core::{
    FmlConverter, HybridTransliterationEngine, LocalPreferences, SimpleMozhiParser,
    SqliteHistoryDatabase,
};
use winmozhi_hooks::{get_foreground_process_name, HookEvent, KeyboardHookService};
use winmozhi_popup::{PopupCommand, PopupController, PopupEvent};

struct SharedState {
    sync_manglish: String,
    generation: u64,
    displayed_manglish: String,
    suggestions: Vec<String>,
    selected_index: usize,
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
    debounce_tx: Sender<(u64, String)>,
    online_tx: Sender<OnlineJob>,
    db_tx: Sender<(String, String)>,
}

impl AppOrchestrator {
    pub fn start<F>(
        engine: Arc<HybridTransliterationEngine>,
        history_db: Arc<SqliteHistoryDatabase>,
        hook: Arc<KeyboardHookService>,
        popup: Arc<PopupController>,
        prefs: Arc<RwLock<LocalPreferences>>,
        on_hook_state_changed: F,
    ) -> Arc<Self>
    where
        F: Fn(bool) + Send + Sync + 'static,
    {
        let (debounce_tx, debounce_rx) = unbounded::<(u64, String)>();
        let (online_tx, online_rx) = unbounded::<OnlineJob>();
        let (db_tx, db_rx) = unbounded::<(String, String)>();

        let orch = Arc::new(Self {
            engine,
            hook,
            popup,
            prefs,
            state: Arc::new(Mutex::new(SharedState {
                sync_manglish: String::new(),
                generation: 0,
                displayed_manglish: String::new(),
                suggestions: Vec::new(),
                selected_index: 0,
            })),
            debounce_tx,
            online_tx,
            db_tx,
        });

        // 1. Persistent DB writer thread (no thread::spawn per Spacebar)
        thread::Builder::new()
            .name("winmozhi-db-writer".to_string())
            .spawn(move || {
                while let Ok((en, ml)) = db_rx.recv() {
                    let _ = history_db.update_word_frequency(&en, &ml);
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

                    if !orch_net.is_generation_current(job.gen_id) {
                        pending = online_rx.recv().ok();
                        continue;
                    }

                    let online = orch_net.engine.get_online_suggestions(&job.word);
                    if !online.is_empty() && orch_net.is_generation_current(job.gen_id) {
                        let merged = HybridTransliterationEngine::merge_suggestions(
                            &job.instant,
                            &online,
                            &job.word,
                        );
                        orch_net.apply_suggestions(&job.word, merged, true);
                    }

                    pending = online_rx.recv().ok();
                }
            })
            .expect("Failed to spawn online worker");

        // 3. Fast 25ms local debouncer thread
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

                    let (gen_id, word) = job;
                    if orch_deb.is_generation_current(gen_id) && !word.trim().is_empty() {
                        let instant = orch_deb.engine.get_instant_suggestions(&word);
                        if orch_deb.is_generation_current(gen_id) {
                            orch_deb.apply_suggestions(&word, instant.clone(), false);

                            let online_enabled = orch_deb
                                .prefs
                                .read()
                                .map(|p| p.is_online_engine_enabled)
                                .unwrap_or(true);
                            if online_enabled {
                                let _ = orch_deb.online_tx.send(OnlineJob {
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
                            let Ok(ev) = msg else { break; };
                            match ev {
                                HookEvent::WordTyped(word) => orch_ev.on_word_typed(word),
                                HookEvent::InsertRequested(trailing) => orch_ev.insert_selection(&trailing),
                                HookEvent::SelectionDelta(delta) => orch_ev.move_selection(delta),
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
                                PopupEvent::ItemClicked(idx) => {
                                    if let Ok(mut st) = orch_ev.state.lock() {
                                        if idx < st.suggestions.len() {
                                            st.selected_index = idx;
                                        }
                                    }
                                    orch_ev.hook.clear_buffer();
                                    orch_ev.insert_selection(" ");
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
            .map(|st| st.generation == gen_id)
            .unwrap_or(false)
    }

    fn on_word_typed(&self, word: String) {
        let gen_id = {
            let mut st = self.state.lock().unwrap();
            st.generation += 1;
            st.sync_manglish = word.clone();
            if word.trim().is_empty() {
                st.displayed_manglish.clear();
                st.suggestions.clear();
                st.selected_index = 0;
            }
            st.generation
        };

        if word.trim().is_empty() {
            self.hook.set_popup_visible(false);
            self.popup.send(PopupCommand::Hide);
        } else {
            let _ = self.debounce_tx.send((gen_id, word));
        }
    }

    fn apply_suggestions(&self, word: &str, suggestions: Vec<String>, preserve_selection: bool) {
        let (should_show, idx, list_clone) = {
            let mut st = self.state.lock().unwrap();
            if st.sync_manglish != word {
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
            (!st.suggestions.is_empty(), restored, st.suggestions.clone())
        };

        self.hook.set_popup_visible(should_show);
        if should_show {
            self.popup.send(PopupCommand::Show {
                manglish: word.to_string(),
                suggestions: list_clone,
                selected_index: idx,
            });
        } else {
            self.popup.send(PopupCommand::Hide);
        }
    }

    fn move_selection(&self, delta: i32) {
        let payload = {
            let mut st = self.state.lock().unwrap();
            let count = st.suggestions.len();
            if count == 0 {
                return;
            }
            let cur = st.selected_index as isize;
            let next = (cur + delta as isize).rem_euclid(count as isize) as usize;
            st.selected_index = next;
            (st.displayed_manglish.clone(), st.suggestions.clone(), next)
        };

        self.popup.send(PopupCommand::Show {
            manglish: payload.0,
            suggestions: payload.1,
            selected_index: payload.2,
        });
    }

    fn insert_selection(&self, trailing_text: &str) {
        let (manglish, chosen) = {
            let mut st = self.state.lock().unwrap();
            st.generation += 1;
            let manglish = std::mem::take(&mut st.sync_manglish);
            let chosen = if !manglish.is_empty()
                && st.displayed_manglish == manglish
                && st.selected_index < st.suggestions.len()
            {
                Some(st.suggestions[st.selected_index].clone())
            } else {
                None
            };
            st.displayed_manglish.clear();
            st.suggestions.clear();
            st.selected_index = 0;
            (manglish, chosen)
        };

        self.hook.set_popup_visible(false);
        self.popup.send(PopupCommand::Hide);

        if manglish.trim().is_empty() {
            if !trailing_text.is_empty() {
                self.hook.replace_word(0, "", trailing_text);
            }
            return;
        }

        let mut malayalam = chosen.unwrap_or_else(|| SimpleMozhiParser::parse(&manglish));
        if malayalam.trim().is_empty() {
            malayalam = manglish.clone();
        }

        let _ = self.db_tx.send((manglish.clone(), malayalam.clone()));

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

        self.hook
            .replace_word(manglish.chars().count(), &malayalam, trailing_text);
    }
}