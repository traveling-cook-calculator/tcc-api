use axum::{
    Router,
    middleware::from_fn_with_state,
    routing::{get, post},
};

use crate::{
    AppState,
    api::auth::{USER_ROLE, require_permission},
};

mod get;
mod sharing;

pub fn routes(app_state: AppState) -> Router<AppState> {
    Router::new()
        // Public: the registration page behind the share link has no login.
        .route(
            "/project/{project_id}/share_team_config/public",
            get(get::get_public_share_config),
        )
        .route(
            "/project/{project_id}/share_team_config",
            post(sharing::create_share_config)
                .layer(from_fn_with_state(
                    app_state.clone(),
                    require_permission(USER_ROLE),
                ))
                .patch(sharing::update_share_config)
                .layer(from_fn_with_state(
                    app_state.clone(),
                    require_permission(USER_ROLE),
                ))
                .get(get::get_share_config)
                .layer(from_fn_with_state(
                    app_state.clone(),
                    require_permission(USER_ROLE),
                ))
                .delete(sharing::delete_share_config)
                .layer(from_fn_with_state(
                    app_state.clone(),
                    require_permission(USER_ROLE),
                )),
        )
}
