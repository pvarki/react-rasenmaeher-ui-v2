use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::{EnrollmentError, StateStorage, invite::deployment_origin};

/// Paul Tol's muted colour scheme, as RGB values.
const MUTED: [u32; 9] = [
    0xCC6677, 0x332288, 0xDDCC77, 0x117733, 0x88CCEE, 0x882255, 0x44AA99, 0x999933, 0xAA4499,
];

#[derive(Clone, Deserialize, Serialize, uniffi::Record)]
pub struct Deployment {
    pub id: String,
    pub origin: String,
    /// The name that the deployment reports. Empty until the app reads it.
    #[serde(default)]
    pub name: String,
    /// An RGB colour that identifies the deployment in the app.
    #[serde(default)]
    pub color: u32,
}

#[derive(Default, Deserialize, Serialize, uniffi::Record)]
pub struct DeploymentList {
    pub deployments: Vec<Deployment>,
    pub selected: Option<String>,
}

#[derive(uniffi::Object)]
pub struct ProfileCatalog {
    storage: Box<dyn StateStorage>,
    operation: Mutex<()>,
}

#[uniffi::export]
impl ProfileCatalog {
    #[uniffi::constructor]
    pub fn new(storage: Box<dyn StateStorage>) -> Self {
        Self {
            storage,
            operation: Mutex::new(()),
        }
    }

    pub fn current(&self) -> Result<DeploymentList, EnrollmentError> {
        let _guard = self
            .operation
            .lock()
            .map_err(|_| EnrollmentError::StorageUnavailable)?;
        self.load()
    }

    pub fn add(&self, origin: String, id: String) -> Result<DeploymentList, EnrollmentError> {
        let origin = deployment_origin(&origin)?;
        if !is_profile_id(&id) {
            return Err(EnrollmentError::StorageUnavailable);
        }
        self.update(|list| {
            // A second request for the same deployment selects the saved one.
            if let Some(saved) = list.deployments.iter().find(|item| item.origin == origin) {
                list.selected = Some(saved.id.clone());
                return Ok(());
            }
            if list.deployments.iter().any(|item| item.id == id) {
                return Err(EnrollmentError::StorageUnavailable);
            }
            list.selected = Some(id.clone());
            let color = next_color(&list.deployments);
            list.deployments.push(Deployment {
                id,
                origin,
                name: String::new(),
                color,
            });
            Ok(())
        })
    }

    /// Save the name that the deployment reports.
    pub fn rename(&self, id: String, name: String) -> Result<DeploymentList, EnrollmentError> {
        self.update(|list| {
            let item = list.deployments.iter_mut().find(|item| item.id == id);
            item.ok_or(EnrollmentError::StorageUnavailable)?.name = name;
            Ok(())
        })
    }

    pub fn select(&self, id: Option<String>) -> Result<DeploymentList, EnrollmentError> {
        self.update(|list| {
            if id
                .as_ref()
                .is_some_and(|id| !list.deployments.iter().any(|item| &item.id == id))
            {
                return Err(EnrollmentError::StorageUnavailable);
            }
            list.selected = id;
            Ok(())
        })
    }

    pub fn remove(&self, id: String) -> Result<DeploymentList, EnrollmentError> {
        self.update(|list| {
            list.deployments.retain(|item| item.id != id);
            if list.selected.as_ref() == Some(&id) {
                list.selected = list.deployments.first().map(|item| item.id.clone());
            }
            Ok(())
        })
    }
}

impl ProfileCatalog {
    fn load(&self) -> Result<DeploymentList, EnrollmentError> {
        let Some(data) = self.storage.read()? else {
            return Ok(DeploymentList::default());
        };
        let mut list: DeploymentList =
            serde_json::from_slice(&data).map_err(|_| EnrollmentError::StorageUnavailable)?;
        // A record from an earlier app version has no colour. The next change saves this one.
        for index in 0..list.deployments.len() {
            if list.deployments[index].color == 0 {
                list.deployments[index].color = next_color(&list.deployments);
            }
        }
        let mut ids = std::collections::HashSet::new();
        let mut origins = std::collections::HashSet::new();
        for item in &list.deployments {
            if !is_profile_id(&item.id)
                || deployment_origin(&item.origin).as_ref().ok() != Some(&item.origin)
                || !ids.insert(item.id.as_str())
                || !origins.insert(item.origin.as_str())
            {
                return Err(EnrollmentError::StorageUnavailable);
            }
        }
        if list.selected.as_deref().is_some_and(|id| !ids.contains(id)) {
            return Err(EnrollmentError::StorageUnavailable);
        }
        Ok(list)
    }

    fn update(
        &self,
        change: impl FnOnce(&mut DeploymentList) -> Result<(), EnrollmentError>,
    ) -> Result<DeploymentList, EnrollmentError> {
        let _guard = self
            .operation
            .lock()
            .map_err(|_| EnrollmentError::StorageUnavailable)?;
        let mut list = self.load()?;
        change(&mut list)?;
        let data = serde_json::to_vec(&list).map_err(|_| EnrollmentError::StorageUnavailable)?;
        self.storage.write(data)?;
        Ok(list)
    }
}

/// Return the first muted colour that no deployment uses. Reuse colours after nine deployments.
fn next_color(deployments: &[Deployment]) -> u32 {
    let free = |color: &&u32| !deployments.iter().any(|item| item.color == **color);
    *MUTED
        .iter()
        .find(free)
        .unwrap_or(&MUTED[deployments.len() % MUTED.len()])
}

fn is_profile_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}
