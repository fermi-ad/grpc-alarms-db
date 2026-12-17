//! Main Module Tests

use std::time::Duration;

use rust_db_lib::testing_utils::TestDataStore;
use rust_grpc_lib::{
    auth::{Access, PolicyTable},
    testing::{ServingStatus, assert_policy_table_conforms, health_status, test_validator},
    tonic::transport::Channel,
};
use tokio::{net::TcpListener, sync::oneshot, time::timeout};

use super::*;
use proto::services::{
    alarm_groups::alarm_group_service_server::AlarmGroupServiceServer,
    alarm_timers::alarm_timer_service_server::AlarmTimerServiceServer,
    alarm_user_layouts::user_layouts_service_server::UserLayoutsServiceServer,
};

//
// Values for tests with env vars are provided in .cargo/config.toml
//

const TEST_KID: &str = "alarms-db-test-kid";

type TestStore = TestDataStore;

#[test]
fn test_build_db_config_reads_env_vars() {
    let config = build_db_config().expect("all env vars should be set");

    assert_eq!(config.host, "db.example.com");
    assert_eq!(config.port, 5432u16);
    assert_eq!(config.username, "alice");
    assert_eq!(config.password, "s3cr3t");
    assert_eq!(config.db_name, "alarmsdb");
}

#[test]
fn test_generate_server_address_uses_configured_address_and_port() {
    let addr = generate_server_address().expect("server address should build");

    assert_eq!(addr.ip(), IpAddr::V6(Ipv6Addr::UNSPECIFIED));
    assert_eq!(addr.port(), 7055);
}

#[tokio::test]
async fn test_start_server_wires_all_services() {
    let data_store = TestDataStore::new(vec![]);
    let result = timeout(
        Duration::from_millis(100),
        start_server(data_store, test_validator(TEST_KID)),
    )
    .await;

    // The server runs indefinitely — a timeout means it started successfully.
    // An immediate Ok(_) or a panic would indicate a wiring failure.
    result.expect_err("server should still be running after 100ms");
}

#[test]
fn every_rpc_is_declared_public() {
    // The service has no authentication yet. If an RPC starts requiring a token,
    // update its attribute and this expectation together.
    let groups = PolicyTable::for_service(
        AlarmGroupServiceServer::<services::alarm_groups::AlarmGroupsServiceImpl<TestStore>>::new,
    );
    let timers = PolicyTable::for_service(
        AlarmTimerServiceServer::<services::alarm_timers::AlarmTimersServiceImpl<TestStore>>::new,
    );
    let layouts = PolicyTable::for_service(
        UserLayoutsServiceServer::<services::user_layouts::UserLayoutsServiceImpl<TestStore>>::new,
    );

    for (table, methods) in [
        (&groups, &["getGroupMetadata", "getGroups"][..]),
        (&timers, &["create", "delete", "read", "update"][..]),
        (&layouts, &["getUserLayouts"][..]),
    ] {
        for method in methods {
            assert_eq!(
                table.lookup(method),
                Some(Access::Public),
                "{method} must be declared #[public]"
            );
        }
        assert_eq!(
            table.policies().count(),
            methods.len(),
            "a new RPC needs an explicit access decision and a row in this test"
        );
    }
}

#[tokio::test]
async fn real_server_serves_health_and_conforms_to_policy_tables() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind a free port");
    let addr = listener.local_addr().expect("local address");
    // Dropping `_stop` ends the server.
    let (_stop, stop_receiver) = oneshot::channel::<()>();
    let data_store = TestDataStore::new(vec![]);
    tokio::spawn(
        GrpcServer::builder(test_validator(TEST_KID))
            .add_service(
                AlarmGroupServiceServer::new,
                services::alarm_groups::AlarmGroupsServiceImpl::new(data_store.clone()),
            )
            .add_service(
                AlarmTimerServiceServer::new,
                services::alarm_timers::AlarmTimersServiceImpl::new(data_store.clone()),
            )
            .add_service(
                UserLayoutsServiceServer::new,
                services::user_layouts::UserLayoutsServiceImpl::new(data_store),
            )
            .serve_on_listener(listener, async {
                let _ = stop_receiver.await;
            }),
    );
    let channel = Channel::from_shared(format!("http://{addr}"))
        .expect("valid endpoint")
        .connect()
        .await
        .expect("connect to the test server");

    for service in [
        "",
        "services.alarm_groups.AlarmGroupService",
        "services.alarm_timers.AlarmTimerService",
        "services.alarm_user_layouts.UserLayoutsService",
    ] {
        assert_eq!(
            health_status(channel.clone(), service)
                .await
                .expect("health RPC should succeed"),
            ServingStatus::Serving,
            "{service:?}"
        );
    }
    assert_policy_table_conforms(
        channel.clone(),
        AlarmGroupServiceServer::<services::alarm_groups::AlarmGroupsServiceImpl<TestStore>>::new,
    )
    .await;
    assert_policy_table_conforms(
        channel.clone(),
        AlarmTimerServiceServer::<services::alarm_timers::AlarmTimersServiceImpl<TestStore>>::new,
    )
    .await;
    assert_policy_table_conforms(
        channel,
        UserLayoutsServiceServer::<services::user_layouts::UserLayoutsServiceImpl<TestStore>>::new,
    )
    .await;
}
