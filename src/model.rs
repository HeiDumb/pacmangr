use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Search,
    Updates,
    Repositories,
    AppImages,
    Orphans,
    Installed,
    Activity,
}

impl Section {
    pub const ALL: [Section; 7] = [
        Section::Search,
        Section::Updates,
        Section::Repositories,
        Section::AppImages,
        Section::Orphans,
        Section::Installed,
        Section::Activity,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Search => "Search",
            Section::Updates => "Updates",
            Section::Repositories => "GitHub",
            Section::AppImages => "AppImages",
            Section::Orphans => "Orphans",
            Section::Installed => "Installed",
            Section::Activity => "Activity",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Section::Search => "⌕",
            Section::Updates => "↻",
            Section::Repositories => "⌘",
            Section::AppImages => "▣",
            Section::Orphans => "⌁",
            Section::Installed => "◉",
            Section::Activity => "◷",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|section| *section == self)
            .unwrap_or(0)
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL[index.min(Self::ALL.len() - 1)]
    }
}

impl fmt::Display for Section {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Package,
    Update,
    Repository,
    RemoteRepository,
    AppImage,
    AppImageCatalog,
    Orphan,
    Installed,
    Activity,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub kind: RowKind,
    pub name: String,
    pub manager: String,
    pub source: String,
    pub version: String,
    pub description: String,
    pub path: String,
    pub remote: String,
    pub project_url: String,
    pub branch: String,
    pub state: String,
    pub installed: bool,
    pub metadata: Vec<(String, String)>,
}

impl Row {
    pub fn new(kind: RowKind, name: impl Into<String>) -> Self {
        Self {
            kind,
            name: name.into(),
            manager: String::new(),
            source: String::new(),
            version: String::new(),
            description: String::new(),
            path: String::new(),
            remote: String::new(),
            project_url: String::new(),
            branch: String::new(),
            state: String::new(),
            installed: false,
            metadata: Vec::new(),
        }
    }

    pub fn package_name(&self) -> &str {
        if matches!(self.manager.as_str(), "emerge" | "npm") {
            &self.name
        } else {
            self.name.split('/').next_back().unwrap_or(&self.name)
        }
    }
}
