use sea_orm::entity::prelude::*;

use super::agent_sessions;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "agent_compactions")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub session_id: String,
    pub created_at: i64,
    pub reason: String,
    pub summary: String,
    pub first_kept_run: Option<i64>,
    pub tokens_before: i64,
    pub retained_tokens: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "agent_sessions::Entity",
        from = "Column::SessionId",
        to = "agent_sessions::Column::Id"
    )]
    AgentSessions,
}

impl Related<agent_sessions::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::AgentSessions.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
