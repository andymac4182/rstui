//! Generated channel activity. Labels are contiguous and values are
//! computed by index. No cells or display strings are built in the view.

use rstui::{
    core::InlineText,
    prelude::*,
    widgets::{Aggregate, Pin, SortKey, TableGroups, TableQuery},
};

pub const REGION: u64 = 1;
pub const TEAM: u64 = 2;
pub const CHANNEL: u64 = 3;
pub const POSTS: u64 = 4;
pub const UNREAD: u64 = 5;
pub const PEOPLE: u64 = 6;
pub const PEAK: u64 = 7;
const REGIONS: [&str; 4] = ["Americas", "EMEA", "Asia", "Oceania"];
const TEAMS: [&str; 5] = ["Support", "Engineering", "Operations", "Research", "Design"];
const ROOMS: [&str; 5] = ["help", "dev", "ops", "lab", "design"];
pub const FIRST_REGION: u64 = 1_000_000;
const FIRST_TEAM: u64 = FIRST_REGION + REGIONS.len() as u64;

pub struct Activity {
    channels: Vec<InlineText<24>>,
}

fn team(row: usize) -> usize {
    (row / REGIONS.len()) % TEAMS.len()
}

impl Activity {
    pub fn sample() -> Self {
        let channels = (0..10_000)
            .map(|i| InlineText::new(format_args!("#{}-{i:04}", ROOMS[team(i)])))
            .collect();
        Self { channels }
    }

    pub fn table(&self) -> TableModel {
        TableModel::new(
            self,
            [
                Column::new(REGION, "Region", 21).limits(8, 32),
                Column::new(TEAM, "Team", 24).limits(8, 38),
                Column::new(CHANNEL, "Channel", 21).limits(8, 60),
                Column::new(POSTS, "Posts · 24h", 16).limits(8, 32),
                Column::new(UNREAD, "Unread", 13).limits(6, 32),
                Column::new(PEOPLE, "Members", 14).limits(7, 32),
                Column::new(PEAK, "Peak / min", 13)
                    .limits(6, 32)
                    .pinned(Pin::End),
            ],
        )
        .expect("unique schema")
    }

    pub fn regroup(&self, ordered: &mut TableModel, groups: &mut TableGroups, sort: &[SortKey]) {
        ordered.project(
            self,
            TableQuery {
                sort,
                ..TableQuery::default()
            },
        );
        groups
            .project(
                self,
                ordered,
                &[REGION, TEAM],
                &[
                    (CHANNEL, Aggregate::Count),
                    (POSTS, Aggregate::Sum),
                    (UNREAD, Aggregate::Sum),
                    (PEOPLE, Aggregate::Sum),
                    (PEAK, Aggregate::Max),
                ],
                |row, column| {
                    // The same team name can occur under several regions. Stable
                    // group IDs include the parent and never overlap channel IDs.
                    let region = row % REGIONS.len();
                    if column == REGION {
                        FIRST_REGION + region as u64
                    } else {
                        FIRST_TEAM + (region * TEAMS.len() + team(row)) as u64
                    }
                },
            )
            .expect("disjoint stable IDs");
    }
}

impl CellSource for Activity {
    fn row_count(&self) -> usize {
        self.channels.len()
    }
    fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
        use CellValue::*;
        let n = row as i64;
        match column {
            REGION => Text(REGIONS[row % REGIONS.len()]),
            TEAM => Text(TEAMS[team(row)]),
            CHANNEL => Text(self.channels[row].as_str()),
            POSTS => Integer(250 + (n * 6719 + 113) % 50_000),
            UNREAD => Integer((n * 31 + 23) % 177),
            PEOPLE => Integer(12 + (n * 213 + 7) % 14_000),
            PEAK => Integer(1 + (n * 19 + 70) % 240),
            _ => Empty,
        }
    }
    fn style(&self, _: usize, column: u64) -> Style {
        match column {
            REGION | TEAM => Style::new().fg(Color::Rgb(135, 163, 188)),
            CHANNEL => Style::new().fg(Color::Rgb(115, 226, 196)),
            _ => Style::new(),
        }
    }
}
