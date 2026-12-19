use std::sync::Arc;
use winmozhi_core::{
    FstOfflineEngine, GoogleOnlineEngine, HybridTransliterationEngine, LearnedStore,
    SimpleMozhiParser,
};
use winmozhi_hooks::{HookEvent, KeyboardHookService};

fn main() {
    let offline = Arc::new(FstOfflineEngine::new());
    let online = Arc::new(GoogleOnlineEngine::new());
    let learned = Arc::new(LearnedStore::open_in_memory());
    let engine = HybridTransliterationEngine::new(offline, online, learned);
    let mut hook = KeyboardHookService::new(true);
    hook.start_hook();

    println!("Winmozhi CLI IME running!");
    println!("Open Notepad, type 'njaan' + Space (or Ctrl+Shift+M to toggle). Press Ctrl+C here to quit.");

    let mut current_word = String::new();

    for event in hook.receiver().iter() {
        match event {
            HookEvent::WordTyped(w) => {
                current_word = w.clone();
                if !w.is_empty() {
                    let instant = engine.get_instant_suggestions(&w);
                    println!("Typed '{w}' -> {:?}", instant);
                }
            }
            HookEvent::InsertRequested(trailing) => {
                if !current_word.is_empty() {
                    let instant = engine.get_instant_suggestions(&current_word);
                    let ml = instant
                        .into_iter()
                        .next()
                        .unwrap_or_else(|| SimpleMozhiParser::parse(&current_word));
                    let len = current_word.chars().count();
                    println!("Replacing '{current_word}' -> '{ml}{trailing}'");
                    hook.replace_word(len, &ml, &trailing);
                    current_word.clear();
                }
            }
            HookEvent::StateChanged(enabled) => {
                println!("Winmozhi enabled: {enabled}");
            }
            HookEvent::SelectionDelta(_) => {}
        }
    }
}