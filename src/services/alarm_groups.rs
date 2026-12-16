//! Alarm Groups Module
//!
//! Contains logic for retrieving and updating alarm groups.
//!
use std::collections::HashMap;

use queries::{ALL_GROUPS_METADATA_QUERY, GROUP_DETAILS_QUERY};
use rust_db_lib::{
    DataRow, DataStore, DataStoreError, DataVal, ParameterizedQuery, QueryParameter,
};
use rust_grpc_lib::{
    access_controlled_service, async_trait,
    auth::PublicContext,
    tonic::{Response, Status},
};
use tracing::{error, info};

use crate::proto::google::protobuf::Empty;
use crate::proto::services::alarm_groups::{
    AlarmGroup, AlarmGroupMetadata, AlarmGroupMetadatum, AlarmGroups, GroupsRequest,
    alarm_group_service_server::{AlarmGroupService, AlarmGroupServiceServer},
};
use crate::utils;

mod queries;

#[cfg(test)]
mod tests;

/// A service wrapping a [`DataStore`] to provide alarm group information, and implementing the Protobuf-defined gRPC service.
pub struct AlarmGroupsServiceImpl<S: DataStore> {
    data_store: S,
}
impl<S: DataStore> AlarmGroupsServiceImpl<S> {
    pub fn new(data_store: S) -> Self {
        Self { data_store }
    }

    /// Retrieves all alarm group metadata.
    async fn get_all_metadata(&self) -> Result<Vec<AlarmGroupMetadatum>, DataStoreError> {
        info!("Query for all alarm group metadata");
        let query_result = self
            .data_store
            .execute_query(ALL_GROUPS_METADATA_QUERY)
            .await?;
        query_result
            .iter()
            .map(create_metadatum)
            .collect::<Result<Vec<_>, DataStoreError>>()
    }

    async fn get_requested_groups(
        &self,
        specified_groups: Vec<String>,
    ) -> Result<Vec<AlarmGroup>, DataStoreError> {
        info!("Query for alarm groups {specified_groups:?}, and associated devices");

        let needed_placeholders = (1..=specified_groups.len())
            .map(|index| format!("${index}"))
            .collect::<Vec<_>>()
            .join(", ");

        let alarm_group_query =
            GROUP_DETAILS_QUERY.replace("{group_name_placeholders}", &needed_placeholders);

        let mut query_builder = ParameterizedQuery::new(alarm_group_query);
        for group in specified_groups {
            query_builder.bind(QueryParameter::Str(group));
        }

        let query_result = self
            .data_store
            .execute_parameterized_query(query_builder)
            .await?;
        rows_to_groups(query_result)
    }
}

#[access_controlled_service]
#[async_trait]
impl<S: DataStore> AlarmGroupService for AlarmGroupsServiceImpl<S> {
    /// Retrieves [`AlarmGroupMetadata`] for all alarm groups.
    #[public]
    async fn get_group_metadata(
        &self,
        _ctx: PublicContext<Empty>,
    ) -> Result<Response<AlarmGroupMetadata>, Status> {
        self.get_all_metadata()
            .await
            .map(|metadata| Response::new(AlarmGroupMetadata { metadata }))
            .map_err(|e| {
                error!("{e}");
                Status::internal(
                    "Failed to retrieve alarm group metadata. See server logs for details.",
                )
            })
    }

    /// Retrieves full [`AlarmGroup`] information for the specified groups.
    #[public]
    async fn get_groups(
        &self,
        ctx: PublicContext<GroupsRequest>,
    ) -> Result<Response<AlarmGroups>, Status> {
        let requested_groups = ctx.message.groups;
        if requested_groups.is_empty() {
            return Err(Status::invalid_argument(
                "\"groups\" field must not be empty.",
            ));
        }
        self.get_requested_groups(requested_groups)
            .await
            .map(|alarm_groups| Response::new(AlarmGroups { alarm_groups }))
            .map_err(|e| {
                error!("{e}");
                Status::internal("Failed to retrieve alarm groups. See server logs for details.")
            })
    }
}

fn create_metadatum<R: DataRow>(row: &R) -> Result<AlarmGroupMetadatum, DataStoreError> {
    Ok(AlarmGroupMetadatum {
        name: row.get("group_name").to_string()?,
        description: row.get("description").to_string()?,
        updated_at: utils::datetime_to_timestamp(row.get("updated_at").to_datetime()?),
        updated_by: row.get("updated_by").to_string()?,
        is_user_category: row.get("group_is_user_category").to_bool()?,
    })
}

fn rows_to_groups<R: DataRow>(rows: Vec<R>) -> Result<Vec<AlarmGroup>, DataStoreError> {
    let mut group_builder = HashMap::new();
    for row in &rows {
        let group_name = row.get("group_name").to_string()?;
        let alarm_group = group_builder
            .entry(group_name)
            .or_insert_with(|| AlarmGroup {
                metadata: create_metadatum(row).ok(),
                devices: Vec::new(),
                groups: Vec::new(),
            });
        let member_name = row.get("member_name").to_string()?;
        if row.get("member_is_group").to_bool()? {
            alarm_group.groups.push(member_name);
        } else {
            alarm_group.devices.push(member_name);
        }
    }
    Ok(group_builder.into_values().collect())
}
