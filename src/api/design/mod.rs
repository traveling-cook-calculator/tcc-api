//! Schedule designs ("Laufzettel") and their uploaded images.
//!
//! Same layout as the other resources: the id of a new resource is chosen by
//! the client and sits in the path (`POST .../design/{design_id}`), writes answer
//! 200 with an empty body, an id that is already used answers 409.
//!
//! Owner routes need the Bearer JWT of the project owner. The participant
//! routes are read only and accept the secret team token (`x-access-token`,
//! never in the URL) or, for a preview, the owner's Bearer JWT.
//!
//! These routes are not behind the global 1 MiB body limit of the other routes:
//! a design may be 256 KiB, an image 2 MiB (`DefaultBodyLimit`; a body that is too
//! large is answered with a JSON 413 by the extractors).

use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware::from_fn_with_state,
    routing::{delete, get, patch, post},
};

use crate::{
    AppState,
    api::auth::{USER_ROLE, require_permission},
    domain::design::{MAX_DESIGN_BYTES, MAX_IMAGE_BYTES},
};

mod design;
mod get;
mod image;
mod limits;
mod response;
mod validate;

pub use limits::DesignLimits;

pub fn routes(app_state: AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/project/{project_id}/designs",
            get(get::list_designs).layer(from_fn_with_state(
                app_state.clone(),
                require_permission(USER_ROLE),
            )),
        )
        .route(
            "/project/{project_id}/design/{design_id}",
            post(design::create_design)
                .layer(DefaultBodyLimit::max(MAX_DESIGN_BYTES))
                .layer(from_fn_with_state(
                    app_state.clone(),
                    require_permission(USER_ROLE),
                )),
        )
        .route(
            "/project/{project_id}/design/{design_id}",
            get(get::get_design).layer(from_fn_with_state(
                app_state.clone(),
                require_permission(USER_ROLE),
            )),
        )
        .route(
            "/project/{project_id}/design/{design_id}",
            patch(design::update_design)
                .layer(DefaultBodyLimit::max(MAX_DESIGN_BYTES))
                .layer(from_fn_with_state(
                    app_state.clone(),
                    require_permission(USER_ROLE),
                )),
        )
        .route(
            "/project/{project_id}/design/{design_id}",
            delete(design::delete_design).layer(from_fn_with_state(
                app_state.clone(),
                require_permission(USER_ROLE),
            )),
        )
        .route(
            "/project/{project_id}/active_design",
            patch(design::set_active_design)
                .layer(DefaultBodyLimit::max(1024))
                .layer(from_fn_with_state(
                    app_state.clone(),
                    require_permission(USER_ROLE),
                )),
        )
        .route(
            "/project/{project_id}/design_image/{image_id}",
            post(image::upload_design_image)
                .layer(DefaultBodyLimit::max(MAX_IMAGE_BYTES))
                .layer(from_fn_with_state(
                    app_state.clone(),
                    require_permission(USER_ROLE),
                )),
        )
        .route(
            "/project/{project_id}/design_image/{image_id}",
            get(image::get_design_image).layer(from_fn_with_state(
                app_state.clone(),
                require_permission(USER_ROLE),
            )),
        )
        .route(
            "/project/{project_id}/design_image/{image_id}",
            delete(image::delete_design_image).layer(from_fn_with_state(
                app_state.clone(),
                require_permission(USER_ROLE),
            )),
        )
        // Participants: authentication happens in the handler (team token or
        // the owner's JWT for a preview).
        .route(
            "/project/{project_id}/team/{team_id}/design",
            get(get::get_team_design),
        )
        .route(
            "/project/{project_id}/team/{team_id}/design/images/{image_id}",
            get(image::get_team_design_image),
        )
}
