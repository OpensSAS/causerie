//! Équipes : un canal principal (le salon de l'équipe) et des canaux rattachés.
//!
//! Être membre de l'équipe, c'est être membre de son canal principal. Rejoindre l'équipe fait
//! rejoindre en plus ses canaux « rejoints automatiquement ». Les autres canaux de l'équipe se
//! rejoignent à la demande depuis la liste des canaux de l'équipe.

use axum::{
    body::Bytes,
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{add_member, can_manage, ok, parse, push_room_state, require_member};
use crate::{auth::AuthUser, error::AppResult, fail, model::get_room, state::AppState};

/// Après l'arrivée de `user_id` dans le canal principal `team_id` : canaux rejoints automatiquement.
pub async fn join_auto(state: &AppState, team_id: i64, user_id: i64) -> AppResult<()> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM rooms WHERE team_id = ? AND auto_join AND archived = FALSE")
        .bind(team_id)
        .fetch_all(&state.db)
        .await?;
    for id in ids {
        let mut conn = state.db.acquire().await?;
        add_member(&mut conn, id, user_id, "member").await?;
        drop(conn);
        push_room_state(state, id, None).await;
    }
    Ok(())
}

/// GET /api/teams/{id}/rooms : canaux de l'équipe visibles par l'utilisateur.
pub async fn rooms(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let (team, member) = require_member(&state, id, user.id).await?;
    if !team.is_team {
        fail!(not_found, "Équipe introuvable");
    }
    let rows: Vec<(i64, String, String, String, bool, bool, i64, bool)> = sqlx::query_as(
        "SELECT r.id, r.name, r.type, r.topic, r.auto_join, r.archived,
                (SELECT COUNT(*) FROM room_members m WHERE m.room_id = r.id),
                EXISTS(SELECT 1 FROM room_members m WHERE m.room_id = r.id AND m.user_id = ?)
         FROM rooms r WHERE r.team_id = ? ORDER BY r.name",
    )
    .bind(user.id)
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let rooms: Vec<Value> = rows
        .into_iter()
        // Un canal privé de l'équipe n'apparaît qu'à ses membres.
        // Un invité ne voit que ses canaux.
        .filter(|r| r.7 || (!user.is_guest() && (r.2 == "public" || user.is_admin())))
        .map(|(id, name, kind, topic, auto_join, archived, members, joined)| {
            json!({ "id": id, "name": name, "type": kind, "topic": topic, "autoJoin": auto_join,
                    "archived": archived, "memberCount": members, "joined": joined })
        })
        .collect();
    Ok(Json(json!({ "rooms": rooms, "canManage": can_manage(&user, &team, &member) })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoomUpdate {
    /// Rattacher (true) ou détacher (false) le canal.
    in_team: Option<bool>,
    auto_join: Option<bool>,
}

/// PATCH /api/teams/{id}/rooms/{room_id} : rattacher, détacher, rejoindre automatiquement.
/// Réservé aux propriétaires de l'équipe ; rattacher un canal existant demande aussi d'en être propriétaire.
pub async fn update_room(
    State(state): State<AppState>,
    user: AuthUser,
    Path((id, room_id)): Path<(i64, i64)>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let input: TeamRoomUpdate = parse(&body)?;
    let (team, member) = require_member(&state, id, user.id).await?;
    if !team.is_team {
        fail!(not_found, "Équipe introuvable");
    }
    if !can_manage(&user, &team, &member) {
        fail!(forbidden, "Seuls les propriétaires de l'équipe gèrent ses canaux");
    }
    let Some(room) = get_room(&state, room_id).await? else { fail!(not_found, "Canal introuvable") };
    if room.kind == "dm" || room.is_team || room.id == id {
        fail!(bad_request, "Ce salon ne peut pas être rattaché à une équipe");
    }
    match input.in_team {
        Some(true) if room.team_id != Some(id) => {
            if room.team_id.is_some() {
                fail!(conflict, "Ce canal fait déjà partie d'une autre équipe");
            }
            let (_, rm) = require_member(&state, room_id, user.id).await?;
            if !can_manage(&user, &room, &rm) {
                fail!(forbidden, "Il faut être propriétaire du canal pour le rattacher");
            }
            sqlx::query("UPDATE rooms SET team_id = ? WHERE id = ?").bind(id).bind(room_id).execute(&state.db).await?;
        }
        Some(false) => {
            if room.team_id != Some(id) {
                fail!(bad_request, "Ce canal ne fait pas partie de l'équipe");
            }
            sqlx::query("UPDATE rooms SET team_id = NULL, auto_join = FALSE WHERE id = ?").bind(room_id).execute(&state.db).await?;
        }
        _ => {
            if room.team_id != Some(id) {
                fail!(bad_request, "Ce canal ne fait pas partie de l'équipe");
            }
        }
    }
    if let Some(auto) = input.auto_join.filter(|_| input.in_team != Some(false)) {
        sqlx::query("UPDATE rooms SET auto_join = ? WHERE id = ?").bind(auto).bind(room_id).execute(&state.db).await?;
        // Passé en « automatique » : les membres de l'équipe y entrent maintenant.
        if auto && !room.auto_join {
            let members: Vec<i64> = sqlx::query_scalar("SELECT user_id FROM room_members WHERE room_id = ?")
                .bind(id)
                .fetch_all(&state.db)
                .await?;
            let mut conn = state.db.acquire().await?;
            for uid in members {
                add_member(&mut conn, room_id, uid, "member").await?;
            }
        }
    }
    push_room_state(&state, room_id, None).await;
    Ok(ok())
}
