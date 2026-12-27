//! OpenAPI response models for the JSON projections in the handlers.
use super::*;
use chrono::{DateTime, Utc};

#[derive(Serialize, ToSchema)]
pub(super) struct Success {
    ok: bool,
}

#[derive(Serialize, ToSchema)]
pub(super) struct Failure {
    code: String,
    message: String,
    trace_id: Uuid,
}

#[derive(Serialize, ToSchema)]
pub(super) struct CurrentUser {
    id: Uuid,
    email: String,
    is_admin: bool,
    phone_masked: Option<String>,
    github_login: Option<String>,
    has_password: bool,
}

#[derive(Serialize, ToSchema)]
pub(super) struct PublicConfig {
    registration_mode: String,
    sms_enabled: bool,
    sms_registration: bool,
    github_enabled: bool,
    github_registration: bool,
}

#[derive(Serialize, ToSchema)]
pub(super) struct SystemConfig {
    version: i64,
    registration_mode: String,
    #[schema(minimum = 1, maximum = 365, default = 7)]
    identity_retention_days: i32,
    profile: String,
    smtp_configured: bool,
    worker_concurrency: String,
    task_timeout_seconds: String,
}

#[derive(Serialize, ToSchema)]
pub(super) struct UpdatedSettings {
    version: i64,
    registration_mode: String,
    #[schema(minimum = 1, maximum = 365)]
    identity_retention_days: i32,
}

#[derive(Serialize, ToSchema)]
pub(super) struct SpaceInfo {
    id: Uuid,
    name: String,
    kind: String,
    owner_id: Uuid,
    role: String,
    version: i64,
    created_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct MemberInfo {
    id: Option<Uuid>,
    user_id: Uuid,
    email: Option<String>,
    role: String,
    active: bool,
    version: i64,
    created_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct InvitationInfo {
    space_id: Option<Uuid>,
    name: Option<String>,
    id: Uuid,
    email: String,
    role: String,
    expires_at: DateTime<Utc>,
    inviter_id: Option<Uuid>,
    created_at: Option<DateTime<Utc>>,
    status: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct Joined {
    space_id: Uuid,
}

#[derive(Serialize, ToSchema)]
pub(super) struct Transferred {
    owner_id: Uuid,
    version: i64,
}

#[derive(Serialize, ToSchema)]
pub(super) struct RoleInfo {
    role: String,
    permissions: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct RoleList {
    version: i64,
    total: i64,
    items: Vec<RoleInfo>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct Effective {
    role: String,
    permissions: Vec<String>,
    user_id: Uuid,
}

#[derive(Serialize, ToSchema)]
pub(super) struct AuditEvent {
    id: Uuid,
    space_id: Uuid,
    repo_id: Option<Uuid>,
    user_id: Option<Uuid>,
    action: String,
    detail: Value,
    trace_id: Uuid,
    created_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct Notice {
    id: Uuid,
    space_id: Uuid,
    repo_id: Option<Uuid>,
    action: String,
    event_id: Uuid,
    created_at: DateTime<Utc>,
    read_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct OAuthConfig {
    instance_id: Uuid,
    version: i64,
    redirect_uri: String,
}

#[derive(Serialize, ToSchema)]
pub(super) struct OAuthIdentity {
    id: Uuid,
    instance_id: Uuid,
    base_url: String,
    provider: String,
    space_id: Uuid,
    version: i64,
    external_id: Option<String>,
    created_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct OAuthStart {
    authorization_url: String,
}

#[derive(Serialize, ToSchema)]
pub(super) struct SpaceInfoPage {
    items: Vec<SpaceInfo>,
    total: i64,
}

#[derive(Serialize, ToSchema)]
pub(super) struct MemberInfoPage {
    items: Vec<MemberInfo>,
    total: i64,
}

#[derive(Serialize, ToSchema)]
pub(super) struct InvitationInfoPage {
    items: Vec<InvitationInfo>,
    total: i64,
}

#[derive(Serialize, ToSchema)]
pub(super) struct AuditEventPage {
    items: Vec<AuditEvent>,
    total: i64,
}

#[derive(Serialize, ToSchema)]
pub(super) struct NoticePage {
    items: Vec<Notice>,
    total: i64,
}

#[derive(Serialize, ToSchema)]
pub(super) struct OAuthIdentityPage {
    items: Vec<OAuthIdentity>,
    total: i64,
}

#[derive(Serialize, ToSchema)]
pub(super) struct LoginSession {
    id: Uuid,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    current: bool,
}

#[derive(Serialize, ToSchema)]
pub(super) struct LoginSessionPage {
    total: i64,
    items: Vec<LoginSession>,
}
