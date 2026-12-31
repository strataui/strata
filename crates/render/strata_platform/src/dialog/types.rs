use std::path::PathBuf;

/// File type filter used by file picker dialogs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

impl DialogFilter {
    /// Creates a new filter with a human-readable display name and allowed file extensions.
    pub fn new(name: impl Into<String>, extensions: &[&str]) -> Self {
        Self {
            name: name.into(),
            extensions: extensions
                .iter()
                .map(|ext| ext.trim_start_matches('.').to_string())
                .collect(),
        }
    }
}

/// Configuration options for opening files.
#[derive(Debug, Clone, Default)]
pub struct OpenFileOptions {
    pub title: Option<String>,
    pub starting_directory: Option<PathBuf>,
    pub filters: Vec<DialogFilter>,
    pub multiple: bool,
}

impl OpenFileOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.starting_directory = Some(directory.into());
        self
    }

    pub fn with_filter(mut self, name: impl Into<String>, extensions: &[&str]) -> Self {
        self.filters.push(DialogFilter::new(name, extensions));
        self
    }

    pub fn with_multiple(mut self, multiple: bool) -> Self {
        self.multiple = multiple;
        self
    }
}

/// Configuration options for saving a file.
#[derive(Debug, Clone, Default)]
pub struct SaveFileOptions {
    pub title: Option<String>,
    pub starting_directory: Option<PathBuf>,
    pub default_name: Option<String>,
    pub filters: Vec<DialogFilter>,
}

impl SaveFileOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.starting_directory = Some(directory.into());
        self
    }

    pub fn with_default_name(mut self, default_name: impl Into<String>) -> Self {
        self.default_name = Some(default_name.into());
        self
    }

    pub fn with_filter(mut self, name: impl Into<String>, extensions: &[&str]) -> Self {
        self.filters.push(DialogFilter::new(name, extensions));
        self
    }
}

/// Configuration options for selecting a folder.
#[derive(Debug, Clone, Default)]
pub struct PickFolderOptions {
    pub title: Option<String>,
    pub starting_directory: Option<PathBuf>,
}

impl PickFolderOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.starting_directory = Some(directory.into());
        self
    }
}

/// Semantic type of message box or alert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MessageBoxType {
    #[default]
    Info,
    Warning,
    Error,
    Question,
}

/// Set of buttons to present in a message box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MessageBoxButtons {
    #[default]
    Ok,
    OkCancel,
    YesNo,
    YesNoCancel,
}

/// Result returned when a user interacts with a message box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageBoxResult {
    Ok,
    Cancel,
    Yes,
    No,
}

/// Mock response for automated test suites.
#[derive(Debug, Clone)]
pub enum DialogMockResponse {
    OpenFile(Option<PathBuf>),
    OpenFiles(Vec<PathBuf>),
    SaveFile(Option<PathBuf>),
    PickFolder(Option<PathBuf>),
    MessageBox(MessageBoxResult),
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub(crate) enum DialogAsyncResult {
    Single(Option<PathBuf>),
    Multiple(Vec<PathBuf>),
}
