use axum::{
    extract::{ws::WebSocketUpgrade, Path, State},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use std::sync::Arc;
use tracing::info;

use sandbox_core::SandboxManager;
use session_manager::SessionManager;
use shared_types::{CreateSessionRequest, SessionStatus};

/// Bearer token the daemon requires. `AGENTICBOX_TOKEN` if set, otherwise a
/// freshly generated random token printed once at startup.
fn daemon_token() -> String {
    match std::env::var("AGENTICBOX_TOKEN") {
        Ok(t) if !t.trim().is_empty() => t.trim().to_string(),
        _ => format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        ),
    }
}

#[derive(Clone)]
struct AppState {
    session_manager: Arc<SessionManager>,
    #[allow(dead_code)]
    sandbox_manager: Arc<SandboxManager>,
    /// Bearer token required on every route except `/health`.
    token: String,
}

/// Constant-time comparison for a shared bearer secret.
fn secret_matches(presented: &str, expected: &str) -> bool {
    let a = presented.as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Rejects requests without a valid bearer token (header or `?token=` for the
/// WebSocket upgrade, which browsers cannot attach headers to).
async fn require_token(
    State(state): State<AppState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let header_ok = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|t| secret_matches(t, &state.token))
        .unwrap_or(false);
    let query_ok = req
        .uri()
        .query()
        .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("token=")))
        .map(|t| secret_matches(t, &state.token))
        .unwrap_or(false);
    if header_ok || query_ok {
        next.run(req).await
    } else {
        axum::response::Response::builder()
            .status(axum::http::StatusCode::UNAUTHORIZED)
            .body(axum::body::Body::from("missing or invalid bearer token"))
            .unwrap()
    }
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    std::fs::create_dir_all("data")?;
    let cwd = std::env::current_dir()?;
    let db_path = cwd.join("data/sessions.db");
    let db_url =
        std::env::var("DATABASE_URL").unwrap_or_else(|_| format!("sqlite:{}", db_path.display()));
    let session_manager = Arc::new(SessionManager::new(&db_url).await?);
    let sandbox_manager = Arc::new(SandboxManager::new()?);
    let token = daemon_token();

    let state = AppState {
        session_manager,
        sandbox_manager,
        token: token.clone(),
    };

    // `/health` stays open for probes; everything else needs the bearer token.
    let protected = Router::new()
        .route("/sessions", post(create_session).get(list_sessions))
        .route("/sessions/:id", get(get_session))
        .route("/sessions/:id/status", post(update_session_status))
        .route("/ws", get(ws_handler))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_token,
        ));

    let app = Router::new()
        .route("/health", get(health))
        .merge(protected)
        .with_state(state);

    // Bind to loopback by default — the daemon must not be reachable from the
    // network. Override with AGENTICBOX_BIND_ADDR for trusted deployments.
    let bind_addr =
        std::env::var("AGENTICBOX_BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".to_string());
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    info!("Daemon listening on {}", listener.local_addr()?);
    info!("API token (Bearer): {}", token);
    axum::serve(listener, app).await?;
    Ok(())
}

async fn health() -> &'static str {
    "ok"
}

async fn create_session(
    State(state): State<AppState>,
    Json(req): Json<CreateSessionRequest>,
) -> Result<Json<shared_types::Session>, axum::http::StatusCode> {
    let session = state
        .session_manager
        .create(req.name, req.model_config, req.permissions, req.identity_id)
        .await
        .map_err(|e| {
            tracing::error!("Failed to create session: {:?}", e);
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        })?;
    Ok(Json(session))
}

async fn list_sessions(
    State(state): State<AppState>,
) -> Result<Json<Vec<shared_types::Session>>, axum::http::StatusCode> {
    let sessions = state
        .session_manager
        .list()
        .await
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(sessions))
}

async fn get_session(
    State(state): State<AppState>,
    Path(id): Path<uuid::Uuid>,
) -> Result<Json<shared_types::Session>, axum::http::StatusCode> {
    let session = state
        .session_manager
        .get(id)
        .await
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(axum::http::StatusCode::NOT_FOUND)?;
    Ok(Json(session))
}

async fn update_session_status(
    State(state): State<AppState>,
    Path(id): Path<uuid::Uuid>,
    Json(status): Json<SessionStatus>,
) -> Result<(), axum::http::StatusCode> {
    state
        .session_manager
        .update_status(id, status)
        .await
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(())
}

async fn ws_handler(ws: WebSocketUpgrade, State(_state): State<AppState>) -> Response {
    ws.on_upgrade(handle_socket)
}

async fn handle_socket(mut socket: axum::extract::ws::WebSocket) {
    use axum::extract::ws::Message;
    while let Some(Ok(msg)) = socket.recv().await {
        if let Message::Text(text) = msg {
            let _ = socket.send(Message::Text(format!("echo: {}", text))).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn app(token: &str) -> Router {
        let state = AppState {
            session_manager: Arc::new(SessionManager::new("sqlite::memory:").await.unwrap()),
            sandbox_manager: Arc::new(SandboxManager::new().unwrap()),
            token: token.to_string(),
        };
        let protected = Router::new()
            .route("/sessions", post(create_session).get(list_sessions))
            .route("/sessions/:id", get(get_session))
            .route("/sessions/:id/status", post(update_session_status))
            .route("/ws", get(ws_handler))
            .route_layer(axum::middleware::from_fn_with_state(
                state.clone(),
                require_token,
            ));
        Router::new()
            .route("/health", get(health))
            .merge(protected)
            .with_state(state)
    }

    fn request(path: &str, auth: Option<&str>) -> axum::http::Request<axum::body::Body> {
        let mut b = axum::http::Request::builder().uri(path).method("GET");
        if let Some(a) = auth {
            b = b.header(axum::http::header::AUTHORIZATION, a);
        }
        b.body(axum::body::Body::empty()).unwrap()
    }

    async fn status(
        app: Router,
        req: axum::http::Request<axum::body::Body>,
    ) -> axum::http::StatusCode {
        use tower::ServiceExt;
        app.oneshot(req).await.unwrap().status()
    }

    #[tokio::test]
    async fn health_is_open() {
        let a = app("tok").await;
        assert_eq!(
            status(a, request("/health", None)).await,
            axum::http::StatusCode::OK
        );
    }

    #[tokio::test]
    async fn sessions_require_token() {
        let a = app("tok").await;
        assert_eq!(
            status(a.clone(), request("/sessions", None)).await,
            axum::http::StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(a.clone(), request("/sessions", Some("Bearer wrong"))).await,
            axum::http::StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(a.clone(), request("/sessions?token=wrong", None)).await,
            axum::http::StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn sessions_accept_bearer_and_query_token() {
        let a = app("tok").await;
        assert_eq!(
            status(a.clone(), request("/sessions", Some("Bearer tok"))).await,
            axum::http::StatusCode::OK
        );
        assert_eq!(
            status(a, request("/sessions?token=tok", None)).await,
            axum::http::StatusCode::OK
        );
    }

    #[tokio::test]
    async fn ws_requires_token() {
        let a = app("tok").await;
        // No upgrade headers -> authorized requests would 400; unauthorized must short-circuit to 401.
        assert_eq!(
            status(a.clone(), request("/ws", None)).await,
            axum::http::StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(a, request("/ws?token=tok", None)).await,
            axum::http::StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn secret_matches_is_exact() {
        assert!(secret_matches("tok", "tok"));
        assert!(!secret_matches("tok", "tok2"));
        assert!(!secret_matches("", "tok"));
    }
}
