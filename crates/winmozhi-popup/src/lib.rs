#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PopupCommand {
    Show {
        manglish: String,
        suggestions: Vec<String>,
        selected_index: usize,
    },
    Hide,
    RefreshStyle,
}