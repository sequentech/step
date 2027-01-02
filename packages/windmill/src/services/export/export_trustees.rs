// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::export_election_event::generate_encrypted_zip;
use crate::postgres::trustee::get_all_trustees;
use crate::services::documents::upload_and_return_document;
use crate::services::tasks_execution::{update_complete, update_fail};
use crate::services::vault::{get_vault, Vault, VaultManagerType};
use anyhow::{anyhow, bail, ensure, Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::types::hasura::core::TasksExecution;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::str::FromStr;
use strum_macros::{Display, EnumString};
use tracing::{info, instrument};
use zip::write::FileOptions;

/// Deployment setting that allows or forbids exporting the trustees.
pub const TRUSTEES_EXPORT_POLICY_ENV_VAR: &str = "WINDMILL_TRUSTEES_EXPORT_POLICY";

/// Fewest characters of the password that encrypts an export, the length of
/// the passwords the admin portal generates.
pub const MIN_EXPORT_PASSWORD_CHARS: usize = 12;

const EXPORT_FILENAME: &str = "export-trustees.zip";

/// Header of a file that `openssl enc` encrypted with a password.
const OPENSSL_SALTED_HEADER: &[u8] = b"Salted__";

/// Whether admins may export the trustees' configurations, private keys
/// included. Exporting is disabled unless the deployment enables it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Display, EnumString)]
#[strum(ascii_case_insensitive)]
pub enum TrusteesExportPolicy {
    #[default]
    Disabled,
    Enabled,
}

impl TrusteesExportPolicy {
    pub fn from_env() -> Result<Self> {
        match std::env::var(TRUSTEES_EXPORT_POLICY_ENV_VAR) {
            Ok(value) => Self::from_setting(Some(&value)),
            Err(std::env::VarError::NotPresent) => Self::from_setting(None),
            Err(std::env::VarError::NotUnicode(_)) => {
                bail!("{TRUSTEES_EXPORT_POLICY_ENV_VAR} is not valid Unicode")
            }
        }
    }

    fn from_setting(value: Option<&str>) -> Result<Self> {
        match value.map(str::trim) {
            None | Some("") => Ok(Self::default()),
            Some(value) => Self::from_str(value).map_err(|_| {
                anyhow!(
                    "{TRUSTEES_EXPORT_POLICY_ENV_VAR} must be {} or {}, got {value:?}",
                    Self::Disabled,
                    Self::Enabled
                )
            }),
        }
    }
}

/// Refuses passwords too short to protect the trustees' private keys.
pub fn check_export_password(password: &str) -> Result<()> {
    ensure!(
        password.chars().count() >= MIN_EXPORT_PASSWORD_CHARS,
        "The export password must have at least {MIN_EXPORT_PASSWORD_CHARS} characters"
    );
    Ok(())
}

/// Key under which a trustee keeps its configuration in the secrets backend,
/// as `trustee.sh` stores it. The AWS backend adds `AWS_SM_KEY_PREFIX` itself.
fn trustee_config_key(vault_type: &VaultManagerType, trustee_name: &str) -> Result<String> {
    ensure!(
        !trustee_name.is_empty()
            && !trustee_name.starts_with('.')
            && trustee_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')),
        "Trustee name {trustee_name:?} is not a TRUSTEE_NAME: use letters, digits, '-', '_' and '.', not starting with '.'"
    );
    match vault_type {
        VaultManagerType::AwsSecretManager => Ok(format!("secrets/{trustee_name}_config")),
        VaultManagerType::HashiCorpVault => Ok(format!("{trustee_name}_config")),
        VaultManagerType::EnvVarMasterSecret => bail!(
            "Trustee configurations cannot be exported with SECRETS_BACKEND={vault_type}: each trustee keeps its configuration in its own TRUSTEE_CONFIG_PATH"
        ),
    }
}

/// Reads the configuration of each trustee, in order, from the secrets
/// backend the trustees write it to.
pub async fn read_trustee_configs(
    vault: Box<dyn Vault + Send>,
    trustee_names: &[String],
) -> Result<Vec<(String, String)>> {
    ensure!(
        !trustee_names.is_empty(),
        "The tenant has no trustees to export"
    );
    let vault_type = vault.vault_type();
    let mut configs = Vec::with_capacity(trustee_names.len());
    for trustee_name in trustee_names {
        let key = trustee_config_key(&vault_type, trustee_name)?;
        let config = vault
            .read_secret(key.clone())
            .await
            .with_context(|| {
                format!("Error reading the configuration of trustee '{trustee_name}'")
            })?
            .ok_or_else(|| {
                anyhow!("Trustee '{trustee_name}' has no configuration at secret '{key}'")
            })?;
        configs.push((trustee_name.clone(), config));
    }
    Ok(configs)
}

/// Writes each trustee's configuration as `<name>/<name>.toml`, the layout
/// the offline installation's `up` script mounts into the trustees.
fn write_trustees_zip(path: &Path, configs: &[(String, String)]) -> Result<()> {
    let mut zip_writer = zip::ZipWriter::new(File::create(path)?);
    let options: FileOptions<()> =
        FileOptions::default().compression_method(zip::CompressionMethod::DEFLATE);
    for (trustee_name, config) in configs {
        zip_writer.start_file(format!("{trustee_name}/{trustee_name}.toml"), options)?;
        zip_writer.write_all(config.as_bytes())?;
    }
    zip_writer.finish()?;
    Ok(())
}

/// Fails unless the file was encrypted by `openssl enc` with a password.
fn ensure_encrypted(path: &Path) -> Result<()> {
    let mut header = [0u8; OPENSSL_SALTED_HEADER.len()];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .context("Error reading the encrypted export")?;
    ensure!(
        header.as_slice() == OPENSSL_SALTED_HEADER,
        "The export was not encrypted"
    );
    Ok(())
}

#[instrument(err, skip(transaction, encryption_password))]
pub async fn read_trustees_config_base(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    document_id: &str,
    encryption_password: &str,
) -> Result<()> {
    let policy = TrusteesExportPolicy::from_env()?;
    ensure!(
        policy == TrusteesExportPolicy::Enabled,
        "Trustee export is disabled in this deployment ({TRUSTEES_EXPORT_POLICY_ENV_VAR}={policy})"
    );
    check_export_password(encryption_password)?;

    let trustee_names = get_all_trustees(transaction, tenant_id)
        .await?
        .into_iter()
        .map(|trustee| {
            trustee
                .name
                .ok_or_else(|| anyhow!("Trustee {} has no name", trustee.id))
        })
        .collect::<Result<Vec<_>>>()?;
    let configs = read_trustee_configs(get_vault()?, &trustee_names).await?;
    info!(
        trustees = configs.len(),
        "Exporting the trustees' configurations"
    );

    // The plain zip never leaves this directory, which is removed on return.
    let dir = tempfile::tempdir().context("Error creating a temporary directory")?;
    let zip_path = dir.path().join(EXPORT_FILENAME);
    let encrypted_zip_path = zip_path.with_extension("ezip");
    write_trustees_zip(&zip_path, &configs)?;
    generate_encrypted_zip(
        zip_path.to_string_lossy().to_string(),
        encrypted_zip_path.to_string_lossy().to_string(),
        encryption_password.to_string(),
    )
    .await?;
    ensure_encrypted(&encrypted_zip_path)?;

    let zip_size = std::fs::metadata(&encrypted_zip_path)?.len();
    upload_and_return_document(
        transaction,
        encrypted_zip_path
            .to_str()
            .ok_or(anyhow!("Empty encrypted zip path"))?,
        zip_size,
        "application/zip",
        tenant_id,
        None,
        EXPORT_FILENAME,
        Some(document_id.to_string()),
        false,
    )
    .await?;

    Ok(())
}

#[instrument(err, skip(transaction, encryption_password))]
pub async fn read_trustees_config(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    document_id: &str,
    encryption_password: &str,
    task_execution: &TasksExecution,
) -> Result<()> {
    let res =
        read_trustees_config_base(transaction, tenant_id, document_id, encryption_password).await;

    match res {
        Ok(_) => {
            update_complete(&task_execution, Some(document_id.to_string()))
                .await
                .context("Failed to update task execution status to COMPLETED")?;
            Ok(())
        }
        Err(err) => {
            let err_str = format!("Failed exporting the trustees: {err:#}");
            update_fail(&task_execution, &err_str).await.context(
                "Failed to update task reading trustees config execution status to FAILED",
            )?;
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::collections::HashMap;
    use std::process::Command;

    const PASSWORD: &str = "Abc-123_xyz.";

    struct FakeVault {
        vault_type: fn() -> VaultManagerType,
        secrets: HashMap<String, String>,
    }

    #[async_trait]
    impl Vault for FakeVault {
        async fn save_secret(&self, _key: String, _value: String) -> Result<()> {
            bail!("read only")
        }

        async fn read_secret(&self, key: String) -> Result<Option<String>> {
            Ok(self.secrets.get(&key).cloned())
        }

        fn vault_type(&self) -> VaultManagerType {
            (self.vault_type)()
        }
    }

    fn vault(vault_type: fn() -> VaultManagerType, secrets: &[(&str, &str)]) -> Box<FakeVault> {
        Box::new(FakeVault {
            vault_type,
            secrets: secrets
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
        })
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn export_is_disabled_unless_the_deployment_enables_it() {
        assert_eq!(
            TrusteesExportPolicy::from_setting(None).unwrap(),
            TrusteesExportPolicy::Disabled
        );
        assert_eq!(
            TrusteesExportPolicy::from_setting(Some("")).unwrap(),
            TrusteesExportPolicy::Disabled
        );
        assert_eq!(
            TrusteesExportPolicy::from_setting(Some("Disabled")).unwrap(),
            TrusteesExportPolicy::Disabled
        );
        assert_eq!(
            TrusteesExportPolicy::from_setting(Some("Enabled")).unwrap(),
            TrusteesExportPolicy::Enabled
        );
        assert_eq!(
            TrusteesExportPolicy::from_setting(Some(" enabled ")).unwrap(),
            TrusteesExportPolicy::Enabled
        );
    }

    #[test]
    fn an_unknown_policy_is_an_error() {
        let err = TrusteesExportPolicy::from_setting(Some("yes")).unwrap_err();
        assert!(
            format!("{err:#}").contains(TRUSTEES_EXPORT_POLICY_ENV_VAR),
            "{err:#}"
        );
    }

    #[test]
    fn short_passwords_are_refused() {
        assert!(check_export_password("").is_err());
        assert!(check_export_password("12345678901").is_err());
        assert!(check_export_password(PASSWORD).is_ok());
    }

    #[test]
    fn config_keys_follow_trustee_sh() {
        assert_eq!(
            trustee_config_key(&VaultManagerType::AwsSecretManager, "trustee1").unwrap(),
            "secrets/trustee1_config"
        );
        assert_eq!(
            trustee_config_key(&VaultManagerType::HashiCorpVault, "trustee1").unwrap(),
            "trustee1_config"
        );
    }

    #[test]
    fn the_env_var_backend_holds_no_trustee_config() {
        let err =
            trustee_config_key(&VaultManagerType::EnvVarMasterSecret, "trustee1").unwrap_err();
        assert!(
            format!("{err:#}").contains("TRUSTEE_CONFIG_PATH"),
            "{err:#}"
        );
    }

    #[test]
    fn names_that_are_not_a_plain_path_segment_are_refused() {
        for name in ["", "../trustee1", "a/b", ".hidden", "trustee 1"] {
            assert!(
                trustee_config_key(&VaultManagerType::AwsSecretManager, name).is_err(),
                "{name:?}"
            );
        }
        assert!(trustee_config_key(&VaultManagerType::AwsSecretManager, "trustee-1_a.b").is_ok());
    }

    #[tokio::test]
    async fn configs_are_read_from_the_secrets_backend() {
        let configs = read_trustee_configs(
            vault(
                || VaultManagerType::AwsSecretManager,
                &[
                    ("secrets/trustee1_config", "config 1"),
                    ("secrets/trustee2_config", "config 2"),
                ],
            ),
            &names(&["trustee1", "trustee2"]),
        )
        .await
        .unwrap();
        assert_eq!(
            configs,
            vec![
                ("trustee1".to_string(), "config 1".to_string()),
                ("trustee2".to_string(), "config 2".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn a_missing_config_names_the_trustee_and_its_key() {
        let err = read_trustee_configs(
            vault(
                || VaultManagerType::AwsSecretManager,
                &[("secrets/trustee1_config", "config 1")],
            ),
            &names(&["trustee1", "trustee2"]),
        )
        .await
        .unwrap_err();
        let message = format!("{err:#}");
        assert!(message.contains("trustee2"), "{message}");
        assert!(message.contains("secrets/trustee2_config"), "{message}");
    }

    #[tokio::test]
    async fn the_master_secret_is_never_exported() {
        // The env var backend answers every key with the master secret.
        let err = read_trustee_configs(
            vault(
                || VaultManagerType::EnvVarMasterSecret,
                &[("trustee1_config", "master secret")],
            ),
            &names(&["trustee1"]),
        )
        .await
        .unwrap_err();
        assert!(!format!("{err:#}").contains("master secret"));
    }

    #[tokio::test]
    async fn an_export_without_trustees_is_refused() {
        assert!(
            read_trustee_configs(vault(|| VaultManagerType::AwsSecretManager, &[]), &[])
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn the_offline_installation_can_decrypt_and_unzip_the_export() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("export.zip");
        let ezip_path = dir.path().join("export.ezip");
        let configs = vec![
            (
                "trustee1".to_string(),
                "signing_key_sk = \"a\"\n".to_string(),
            ),
            (
                "trustee2".to_string(),
                "signing_key_sk = \"b\"\n".to_string(),
            ),
        ];
        write_trustees_zip(&zip_path, &configs).unwrap();
        generate_encrypted_zip(
            zip_path.to_string_lossy().to_string(),
            ezip_path.to_string_lossy().to_string(),
            PASSWORD.to_string(),
        )
        .await
        .unwrap();
        ensure_encrypted(&ezip_path).unwrap();

        // The commands of scripts/airgap-files/up.
        let decrypted = dir.path().join("trustees-export.zip");
        let status = Command::new("openssl")
            .args(["enc", "-d", "-aes-256-cbc", "-in"])
            .arg(&ezip_path)
            .arg("-out")
            .arg(&decrypted)
            .arg("-pass")
            .arg(format!("pass:{PASSWORD}"))
            .args(["-md", "md5"])
            .status()
            .unwrap();
        assert!(status.success());
        let mut archive = zip::ZipArchive::new(File::open(&decrypted).unwrap()).unwrap();
        for (name, config) in &configs {
            let mut contents = String::new();
            archive
                .by_name(&format!("{name}/{name}.toml"))
                .unwrap()
                .read_to_string(&mut contents)
                .unwrap();
            assert_eq!(&contents, config);
        }
    }

    #[test]
    fn a_plain_zip_is_not_taken_as_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("export.zip");
        write_trustees_zip(&zip_path, &[("trustee1".to_string(), "x".to_string())]).unwrap();
        assert!(ensure_encrypted(&zip_path).is_err());
        assert!(ensure_encrypted(&dir.path().join("missing.ezip")).is_err());
    }
}
