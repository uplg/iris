//! Live TV moved to `SéléoTV`. The APKs already shipped still open their Live
//! screen and show the `message` of a refusal as is, so every former
//! `/api/livetv/*` path answers with the move.

use axum::Router;
use axum::routing::any;

use crate::error::ApiError;

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/", any(moved))
        .route("/{*rest}", any(moved))
}

async fn moved() -> ApiError {
    ApiError::LiveTvMoved
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn every_former_path_says_where_live_tv_went() {
        for path in [
            "",
            "/countries",
            "/fr/channels",
            "/fr/channels/tf1/master.m3u8",
        ] {
            let res = Router::<()>::new()
                .nest("/livetv", router())
                .oneshot(
                    Request::get(format!("/livetv{path}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::GONE, "{path}");
            let body = axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap();
            let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(json["error"], "live_tv_moved");
            assert!(json["message"].as_str().unwrap().contains("SéléoTV"));
        }
    }
}
