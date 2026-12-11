//! `GET /api/settings/backup` 的线上形状。
//!
//! 薄壳：文本在 [`crate::settings_api`]。本条**不在** `auth::is_public_path` 名单里：
//! 备份含偏好表全量，口令模式下必须带 bearer。

use std::sync::Arc;

use axum::{extract::State, Json};

use super::super::{map_app_error, HttpErrorResponse, WebState};
use crate::db_async;
use crate::settings_api::{self, SettingsBackup};

pub(crate) async fn settings_backup_get(
    State(s): State<Arc<WebState>>,
) -> Result<Json<SettingsBackup>, HttpErrorResponse> {
    let pool = s.pool.clone();
    db_async::run(move || settings_api::backup(&pool))
        .await
        .map(Json)
        .map_err(map_app_error)
}

#[cfg(test)]
#[path = "settings_backup_test.rs"]
mod tests;
