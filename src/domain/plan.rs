use chrono::{DateTime, Utc};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Hosting {
    pub name: Uuid,            // Course ID
    pub host: Uuid,            // Team ID
    pub guest_list: Vec<Uuid>, // Team ID
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub id: Uuid,
    pub hosting_list: Vec<Hosting>,
    pub stale_at: Option<DateTime<Utc>>,
}

#[derive(Debug)]
pub enum PlanSortOption {
    CreatedAsc,
    CreatedDesc,
    NameAsc,
    NameDesc,
    EditedAsc,
    EditedDesc,
}

impl Default for PlanSortOption {
    fn default() -> Self {
        PlanSortOption::CreatedDesc
    }
}
