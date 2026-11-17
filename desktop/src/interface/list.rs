use super::metrics::{complete, downloading};
use crate::library::{Row, State};
use std::{cmp::Ordering, collections::HashSet};
use torrent_engine::Phase;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Filter {
    #[default]
    All,
    Downloading,
    Seeding,
    Complete,
    Paused,
    Failed,
}

impl Filter {
    pub(super) fn matches(self, row: &Row) -> bool {
        match self {
            Self::All => true,
            Self::Downloading => downloading(row),
            Self::Seeding => row.state == State::Running && row.progress.phase == Phase::Seeding,
            Self::Complete => complete(row),
            Self::Paused => row.state == State::Paused,
            Self::Failed => row.state == State::Failed,
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::All => "Все торренты",
            Self::Downloading => "Загружаются",
            Self::Seeding => "Раздаются",
            Self::Complete => "Завершённые",
            Self::Paused => "На паузе",
            Self::Failed => "Ошибки",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Column {
    Name,
    Size,
    Progress,
    State,
    Down,
    Up,
    Remaining,
    Seeds,
    Leeches,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Presentation {
    #[default]
    Table,
    Cards,
}

#[derive(Default)]
pub(crate) struct TorrentList {
    pub(super) filter: Filter,
    pub(super) tag: Option<String>,
    pub(super) sort: Option<(Column, bool)>,
    pub(super) presentation: Presentation,
    selected: HashSet<String>,
    anchor: Option<String>,
}

impl TorrentList {
    pub(super) fn rows<'a>(&self, rows: &'a [Row], query: &str) -> Vec<&'a Row> {
        let mut visible: Vec<_> = rows
            .iter()
            .filter(|row| {
                self.filter.matches(row)
                    && self
                        .tag
                        .as_ref()
                        .is_none_or(|tag| row.tag.as_ref() == Some(tag))
                    && (query.is_empty() || row.progress.name.to_lowercase().contains(query))
            })
            .collect();
        if let Some((column, descending)) = self.sort {
            match column {
                Column::Name => {
                    visible.sort_by_cached_key(|row| row.progress.name.to_lowercase());
                }
                Column::Seeds | Column::Leeches => {
                    visible.sort_by_cached_key(|row| {
                        super::metrics::peer_count_values(row, column == Column::Seeds)
                    });
                }
                _ => visible.sort_by(|a, b| column.compare(a, b)),
            }
            if descending {
                visible.reverse();
            }
        }
        visible
    }

    pub(super) fn sort_by(&mut self, column: Column) {
        self.sort = Some((column, self.sort == Some((column, false))));
    }

    pub(super) fn contains(&self, row: &Row) -> bool {
        self.selected.contains(&row.id)
    }

    pub(super) fn toggle_visible(&mut self, rows: &[&Row]) {
        if rows.iter().all(|row| self.contains(row)) {
            for row in rows {
                self.selected.remove(&row.id);
            }
        } else {
            self.selected.extend(rows.iter().map(|row| row.id.clone()));
        }
        self.anchor = None;
    }

    pub(super) fn retain(&mut self, rows: &[Row]) {
        if self.selected.is_empty() && self.anchor.is_none() {
            return;
        }
        let existing: HashSet<_> = rows.iter().map(|row| row.id.as_str()).collect();
        self.selected.retain(|id| existing.contains(id.as_str()));
        if self
            .anchor
            .as_deref()
            .is_some_and(|id| !existing.contains(id))
        {
            self.anchor = None;
        }
    }

    pub(super) fn clear(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    pub(super) fn select(&mut self, rows: &[&Row], index: usize, toggle: bool, range: bool) {
        let id = &rows[index].id;
        if range
            && let Some(anchor) = &self.anchor
            && let Some(start) = rows.iter().position(|row| &row.id == anchor)
        {
            if !toggle {
                self.selected.clear();
            }
            self.selected.extend(
                rows[start.min(index)..=start.max(index)]
                    .iter()
                    .map(|row| row.id.clone()),
            );
            return;
        }
        if !toggle {
            self.selected.clear();
        }
        if !self.selected.remove(id) {
            self.selected.insert(id.clone());
        }
        self.anchor = Some(id.clone());
    }
}

impl Column {
    fn compare(self, a: &Row, b: &Row) -> Ordering {
        let (x, y) = (&a.progress, &b.progress);
        let percent = |row: &Row| {
            if complete(row) {
                1.0
            } else {
                row.progress.verified as f64 / row.progress.total.max(1) as f64
            }
        };
        let eta = |row: &Row| {
            if complete(row) {
                Some(std::time::Duration::ZERO)
            } else if row.state == State::Running {
                row.progress.eta()
            } else {
                None
            }
        };
        match self {
            Self::Name | Self::Seeds | Self::Leeches => unreachable!("column uses a cached key"),
            Self::Size => x.total.cmp(&y.total),
            Self::Progress => percent(a).total_cmp(&percent(b)),
            Self::State => state_order(a).cmp(&state_order(b)),
            Self::Down => x.down_rate.cmp(&y.down_rate),
            Self::Up => x.up_rate.cmp(&y.up_rate),
            Self::Remaining => eta(a).cmp(&eta(b)),
        }
    }
}

fn state_order(row: &Row) -> u8 {
    match row.state {
        State::Running => match row.progress.phase {
            Phase::Queued => 0,
            Phase::Metadata => 0,
            Phase::Checking => 1,
            Phase::Waiting => 2,
            Phase::WaitingData => 3,
            Phase::Downloading => 4,
            Phase::Seeding => 5,
        },
        State::Paused => 6,
        State::Pausing => 7,
        State::Failed => 8,
        State::Removing => 9,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use torrent_engine::{Journal, Progress};

    #[test]
    fn selection_follows_ids_across_sorting_and_filters() {
        let rows = ["c", "a", "b", "d"].map(|name| Row {
            safety: crate::library::SafetyOptions::default(),
            id: name.into(),
            folder: Default::default(),
            progress: Progress::new(name),
            state: if name == "b" {
                State::Paused
            } else {
                State::Running
            },
            error: String::new(),
            journal: Journal::default(),
            inspecting_files: false,
            files_note: None,
            tag: None,
            tag_color: None,
            magnet: None,
            metainfo_known: false,
            added_at: None,
            speeds: Default::default(),
        });
        let mut list = TorrentList::default();
        let visible = list.rows(&rows, "");
        list.select(&visible, 1, false, false); // a
        list.sort_by(Column::Name);
        let visible = list.rows(&rows, "");
        assert_eq!(
            visible
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c", "d"]
        );
        list.select(&visible, 2, false, true); // a–c
        list.select(&visible, 1, true, false); // a, c
        assert_eq!(visible.iter().filter(|row| list.contains(row)).count(), 2);
        list.filter = Filter::Paused;
        assert_eq!(list.rows(&rows, "")[0].id, "b");
        assert!(!list.contains(&rows[2]));
        let paused = list.rows(&rows, "");
        list.toggle_visible(&paused);
        assert!(list.contains(&rows[2]));
        list.toggle_visible(&paused);
        assert!(!list.contains(&rows[2]));
        list.filter = Filter::All;
        list.sort_by(Column::Name);
        let visible = list.rows(&rows, "");
        assert_eq!(visible[0].id, "d");
        assert!(list.contains(visible[1]));
        assert!(list.contains(visible[3]));
    }
}
