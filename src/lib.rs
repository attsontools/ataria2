mod client;
mod download_attempt;
mod endpoint;
mod github_acceleration;
mod protocol;
mod server;
mod service;
mod service_cli;
mod standalone_service;
mod storage;
mod supervisor;

pub use client::{ServiceClient, ServiceClientError};
pub use download_attempt::{should_retry_with_accelerator, AttemptFailure};
pub use endpoint::{read_endpoint, write_endpoint, Endpoint};
pub use github_acceleration::{
    accelerated_url, normalize_accelerator_url, DEFAULT_GITHUB_ACCELERATOR_URL,
};
pub use protocol::{
    negotiate, ErrorEnvelope, HandshakeRequest, ServiceCapabilities, ServiceError,
    ServiceHandshake, ServiceHandshakeResponse, ServiceReply, ServiceRequest, APP_ID, DATA_API,
    HOST_API, SERVICE_API,
};
pub type ServiceEvent = DownloadEventPayload;
pub use server::ServiceServer;
pub use service::DownloadService;
pub use service_cli::{parse_service_args, ServiceRunOptions};
pub use standalone_service::StandaloneService;
pub use storage::{
    DownloadEventPayload, DownloadSettings, DownloadStatus, DownloadTask, MigrationOutcome,
    TaskStore,
};
pub use supervisor::{
    CommandServiceLauncher, ServiceLaunchSpec, ServiceLauncher, ServiceProcess, ServiceSupervisor,
    ServiceSupervisorError,
};
