//! gRPC Alarms Database service
//!
//! Provides access to persistent data related to alarms via remote procedure calls.
//! Encapsulates the logic for connecting to the database so consuming services are unaware of
//! the specifics of the database implementation.

use std::{
    env::{self, VarError},
    error::Error,
    net::{IpAddr, Ipv6Addr, SocketAddr},
    sync::Arc,
};

use proto::services::{
    alarm_groups::alarm_group_service_server::AlarmGroupServiceServer,
    alarm_timers::alarm_timer_service_server::AlarmTimerServiceServer,
    alarm_user_layouts::user_layouts_service_server::UserLayoutsServiceServer,
};
use rust_db_lib::{
    DataStore,
    postgres::{PostgresConfig, PostgresDataStore},
};
use rust_env_var_lib::env_var;
use rust_grpc_lib::{
    auth::{KeyValidator, KeyValidatorConfig, TokenValidator},
    server::GrpcServer,
};
use services::{
    alarm_groups::AlarmGroupsServiceImpl, alarm_timers::AlarmTimersServiceImpl,
    user_layouts::UserLayoutsServiceImpl,
};
use tracing::info;

mod logging;
mod proto;
mod services;
mod utils;

#[cfg(test)]
mod tests;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    logging::setup_logging()?;

    let config = build_db_config()?;
    let data_store = PostgresDataStore::new(config).await?;
    let validator = Arc::new(KeyValidator::new(KeyValidatorConfig::from_env()?)?);
    start_server(data_store, validator).await
}

fn build_db_config() -> Result<PostgresConfig, Box<dyn Error>> {
    Ok(PostgresConfig {
        host: env::var("DATABASE_HOST")?,
        port: env_var::get("DATABASE_PORT")
            .to_option()
            .ok_or(VarError::NotPresent)?,
        username: env::var("DATABASE_USER")?,
        password: env::var("DATABASE_PASS")?,
        db_name: env::var("DATABASE_NAME")?,
        ..Default::default()
    })
}

fn generate_server_address() -> Result<SocketAddr, Box<dyn Error>> {
    let port = env_var::get("ALARM_GRPC_SERVER_PORT")
        .to_option()
        .ok_or(VarError::NotPresent)?;
    let addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port);
    info!("***** Alarm gRPC Server is running at: {addr} *******");
    Ok(addr)
}

async fn start_server<S: DataStore, V: TokenValidator>(
    data_store: S,
    validator: Arc<V>,
) -> Result<(), Box<dyn Error>> {
    GrpcServer::builder(validator)
        .add_service(
            AlarmGroupServiceServer::new,
            AlarmGroupsServiceImpl::new(data_store.clone()),
        )
        .add_service(
            AlarmTimerServiceServer::new,
            AlarmTimersServiceImpl::new(data_store.clone()),
        )
        .add_service(
            UserLayoutsServiceServer::new,
            UserLayoutsServiceImpl::new(data_store),
        )
        .serve(generate_server_address()?)
        .await?;
    Ok(())
}
