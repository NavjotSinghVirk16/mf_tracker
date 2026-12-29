use crate::admin_ops::services::config_manager::{ModuleConfigSection, UpdateModuleConfigRequest, list_all_module_configs, update_module_config};
use crate::state::{AdminUser, ErrorResponse};
use axum::{Json, extract::Path, http::StatusCode};

pub async fn get_all_configs_handler(_admin: AdminUser) -> Result<Json<Vec<ModuleConfigSection>>, (StatusCode, Json<ErrorResponse>)> {
    list_all_module_configs()
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e })))
}

pub async fn update_module_config_handler(
    _admin: AdminUser,
    Path(module): Path<String>,
    Json(payload): Json<UpdateModuleConfigRequest>,
) -> Result<Json<ModuleConfigSection>, (StatusCode, Json<ErrorResponse>)> {
    update_module_config(module.trim(), &payload.values)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))
}
