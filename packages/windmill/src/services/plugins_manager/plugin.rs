// SPDX-FileCopyrightText: 2025 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::plugins_manager::plugin_db_manager::{
    PluginDbManager, PluginTransactionsManager, TxnHost,
};
use crate::services::vote_notifications::contract::Signer;
use anyhow::{anyhow, Context, Result};
use core::{option::Option::None, result::Result::Err};
use sequent_core::{
    plugins_wit::lib::{
        authorization_bindings::plugins_manager::jwt::authorization::{
            add_to_linker as add_auth_to_linker, Host as HostAuth,
        },
        plugin_bindings::{plugins_manager::common::types::Manifest, Plugin as PluginInterface},
        signing_bindings::plugins_manager::signing::jws::{
            add_to_linker as add_signing_to_linker, Host as HostSigning,
        },
        transactions_manager_bindings::plugins_manager::transactions_manager::transaction::add_to_linker as add_transaction_linker,
    },
    services::{authorization::authorize, jwt::JwtClaims},
    types::permissions::Permissions,
};
use serde_json::Value;
use std::str::FromStr;
use std::sync::Arc;
use tokio::sync::Mutex;
use wasmtime::component::{Component, Func, HasData, Instance, Linker, ResourceTable, Val};
use wasmtime::{Engine, Store};
use wasmtime_wasi::p2::add_to_linker_async;
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

/// Represents a value that can be passed to or returned from a plugin hook.
#[derive(Debug, Clone)]
pub enum HookValue {
    S32(i32),
    U32(u32),
    String(String),
    Bool(bool),
    Result(core::result::Result<Option<Box<HookValue>>, Option<Box<HookValue>>>),
    Option(Option<Box<HookValue>>),
}

impl From<i32> for HookValue {
    fn from(value: i32) -> Self {
        HookValue::S32(value)
    }
}

impl From<u32> for HookValue {
    fn from(value: u32) -> Self {
        HookValue::U32(value)
    }
}

impl From<&str> for HookValue {
    fn from(value: &str) -> Self {
        HookValue::String(value.to_string())
    }
}

impl HookValue {
    pub fn to_val(&self) -> Val {
        match self {
            HookValue::S32(v) => Val::S32(*v),
            HookValue::U32(v) => Val::U32(*v),
            HookValue::String(v) => Val::String(v.clone()),
            HookValue::Bool(v) => Val::Bool(*v),
            HookValue::Result(Ok(opt)) => {
                Val::Result(Ok(opt.as_ref().map(|v| Box::new(v.to_val()))))
            }
            HookValue::Result(Err(opt)) => {
                Val::Result(Err(opt.as_ref().map(|v| Box::new(v.to_val()))))
            }
            HookValue::Option(Some(opt)) => Val::Option(Some(Box::new(opt.to_val()))),
            HookValue::Option(None) => Val::Option(None),
        }
    }

    pub fn from_val(val: Val) -> Result<Self, anyhow::Error> {
        Ok(match val {
            Val::S32(v) => HookValue::S32(v),
            Val::U32(v) => HookValue::U32(v),
            Val::String(s) => HookValue::String(s),
            Val::Bool(b) => HookValue::Bool(b),
            Val::Result(Ok(Some(v))) => {
                HookValue::Result(Ok(Some(Box::new(HookValue::from_val(*v)?))))
            }
            Val::Result(Ok(None)) => HookValue::Result(Ok(None)),
            Val::Result(Err(Some(err_box))) => {
                let err_val = *err_box;
                HookValue::Result(Err(Some(Box::new(HookValue::from_val(err_val)?))))
            }
            Val::Option(Some(opt_box)) => {
                let opt_val = *opt_box;
                HookValue::Option(Some(Box::new(HookValue::from_val(opt_val)?)))
            }
            Val::Option(None) => HookValue::Option(None),
            _ => return Err(anyhow::anyhow!("Unsupported Val type: {:?}", val)),
        })
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            HookValue::S32(v) => Some(*v),
            HookValue::U32(v) => Some(*v as i32),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            HookValue::String(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_results_json(&self) -> Result<Value> {
        match self {
            HookValue::Result(Ok(Some(boxed_value))) => match &**boxed_value {
                HookValue::String(value) => {
                    let json_value: Value = serde_json::from_str(value)
                        .map_err(|e| anyhow!("Failed to parse string as JSON: {}", e))?;
                    Ok(json_value)
                }
                _ => Err(anyhow!("Unexpected boxed hook value type")),
            },
            HookValue::Result(Ok(None)) => Err(anyhow!("No value returned from plugin hook")),
            HookValue::Result(Err(Some(e))) => match &**e {
                HookValue::String(e) => Err(anyhow!("Plugin hook error: {}", e)),
                _ => Err(anyhow!("Error executing plugin hook")),
            },
            _ => Err(anyhow!("Unexpected hook value type")),
        }
    }
}

pub struct PluginStore {
    pub wasi: WasiCtx,
    pub resource_table: ResourceTable,
    pub transactions_manager: PluginTransactionsManager,
    pub plugin_auth: PluginAuth,
    pub plugin_signing: PluginSigning,
}

impl WasiView for PluginStore {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.resource_table,
        }
    }
}

#[derive(Clone)]
pub struct Plugin {
    pub name: String,
    pub component: Component,
    pub instance: Arc<Mutex<(Store<PluginStore>, Instance)>>,
    pub manifest: Manifest,
}

impl Plugin {
    /// Initializes a plugin from WASM bytes, setting up the necessary environment and returning a Plugin instance.
    /// Read Manifest from the plugin's common interface.
    pub async fn init_plugin_from_wasm_bytes(
        engine: &Engine,
        wasm_bytes: Vec<u8>,
        wasm_file_name: String,
    ) -> Result<Option<Self>> {
        let mut linker = Linker::<PluginStore>::new(engine);
        let component = Component::new(engine, wasm_bytes)?;

        let wasi: WasiCtx = WasiCtx::builder().inherit_stdio().build();
        add_to_linker_async(&mut linker)?;

        let hasura_manager = Arc::new(Mutex::new(PluginDbManager::init()));
        let keycloak_manager = Arc::new(Mutex::new(PluginDbManager::init()));

        let transactions_manager =
            PluginTransactionsManager::new(hasura_manager.clone(), keycloak_manager.clone());

        let plugin_store = PluginStore {
            resource_table: ResourceTable::new(),
            wasi: wasi,
            transactions_manager,
            plugin_auth: PluginAuth::new(),
            plugin_signing: PluginSigning::default(),
        };

        let mut store = Store::new(engine, plugin_store);

        add_transaction_linker::<_, TxnHost>(&mut linker, |s: &mut PluginStore| {
            &mut s.transactions_manager
        })?;

        add_auth_to_linker::<_, AuthHost>(&mut linker, |store: &mut PluginStore| {
            &mut store.plugin_auth
        })?;

        add_signing_to_linker::<_, SigningHost>(&mut linker, |store: &mut PluginStore| {
            &mut store.plugin_signing
        })?;

        let instance = linker.instantiate_async(&mut store, &component).await?;

        let plugin_common_instance = match PluginInterface::instantiate_async(
            &mut store, &component, &linker,
        )
        .await
        {
            Ok(instance) => instance,
            Err(e) => {
                println!(
                "Component {} does not seem to implement the common plugin interface or failed to instantiate it: {}",
                wasm_file_name, e
            );
                return Ok(None);
            }
        };

        let plugin_manifest = plugin_common_instance
            .plugins_manager_common_plugin_common()
            .call_get_manifest(&mut store)
            .await
            .ok()
            .context("Failed to get plugin manifest")?;

        Ok(Some(Self {
            name: plugin_manifest.plugin_name.clone(),
            component,
            instance: Arc::new(Mutex::new((store, instance))),
            manifest: plugin_manifest.clone(),
        }))
    }

    // Calls a hook dynamically with the provided arguments and expected result values.
    // args: Vec<HookValue> - The arguments to pass to the hook.
    // expected_result: Vec<HookValue> - The expected result values from the hook (call_async will fill these).
    // Returns a Result containing a vector of HookValue results from the hook call.
    pub async fn call_hook(
        &self,
        hook: &str,
        args: Vec<HookValue>,
        expected_result: Vec<HookValue>,
    ) -> Result<Vec<HookValue>> {
        self.call_hook_signing(hook, args, expected_result, None)
            .await
    }

    /// Calls a hook that may ask the host for signatures. `signer` answers
    /// the plugin's `jws.sign` for this call only: it is set and cleared
    /// under the instance's lock, so a call never signs with the signer of
    /// another.
    pub async fn call_hook_signing(
        &self,
        hook: &str,
        args: Vec<HookValue>,
        expected_result: Vec<HookValue>,
        signer: Option<Arc<dyn Signer>>,
    ) -> Result<Vec<HookValue>> {
        let mut guard = self.instance.lock().await;
        let (store, instance) = &mut *guard;
        store.data_mut().plugin_signing.signer = signer;
        // Cleared when the guard goes, also when the call panics or its
        // future is dropped before it ends.
        let signing = ClearSigner(store);
        Self::call_locked(
            &self.component,
            &mut *signing.0,
            instance,
            hook,
            args,
            expected_result,
        )
        .await
    }

    async fn call_locked(
        component: &Component,
        store: &mut Store<PluginStore>,
        instance: &mut Instance,
        hook: &str,
        args: Vec<HookValue>,
        expected_result: Vec<HookValue>,
    ) -> Result<Vec<HookValue>> {
        let func_index = component
            .get_export_index(None, hook)
            .context(anyhow!("Export {hook} not found in component"))?;

        let func: Func = instance
            .get_func(&mut *store, &func_index)
            .context(anyhow!("Function {hook} not found in instance"))?;

        let wasm_args: Vec<_> = args.into_iter().map(|arg| arg.to_val()).collect();
        let mut results: Vec<Val> = expected_result
            .iter()
            .map(|expected| expected.to_val()) // These are placeholders, their *type* is important.
            .collect();

        func.call_async(&mut *store, &wasm_args, results.as_mut_slice())
            .await
            .map_err(|e| anyhow!("Failed to call hook {hook}: {e}"))?;

        results
            .into_iter()
            .map(HookValue::from_val)
            .collect::<Result<Vec<_>>>()
    }
}

/// Removes the signer of a hook call from the plugin's store when dropped.
struct ClearSigner<'a>(&'a mut Store<PluginStore>);

impl Drop for ClearSigner<'_> {
    fn drop(&mut self) {
        self.0.data_mut().plugin_signing.signer = None;
    }
}

/// The signer of the hook call in progress, if it has one.
#[derive(Default)]
pub struct PluginSigning {
    signer: Option<Arc<dyn Signer>>,
}

struct SigningHost;

impl HasData for SigningHost {
    type Data<'a> = &'a mut PluginSigning;
}

impl HostSigning for PluginSigning {
    async fn sign(&mut self, payload: String, typ: Option<String>) -> Result<String, String> {
        let signer = self
            .signer
            .as_ref()
            .ok_or("This hook has no signing keys")?;
        signer
            .jws_sign(&payload, typ.as_deref())
            .map_err(|err| format!("{err:#}"))
    }
}

pub struct PluginAuth;

impl PluginAuth {
    pub fn new() -> Self {
        PluginAuth
    }
}

struct AuthHost;

impl HasData for AuthHost {
    type Data<'a> = &'a mut PluginAuth;
}

impl HostAuth for PluginAuth {
    async fn authorize(
        &mut self,
        claims: String,
        allow_super_admin_auth: bool,
        tenant_id_opt: Option<String>,
        permissions: Vec<String>,
    ) -> Result<(), String> {
        let claims: JwtClaims =
            serde_json::from_str(&claims).map_err(|e| format!("Failed to parse claims: {e}"))?;

        let parsed_permissions: Vec<Permissions> = permissions
            .into_iter()
            .filter_map(|p_str| match Permissions::from_str(&p_str) {
                Ok(perm_enum) => Some(perm_enum),
                Err(e) => {
                    println!(
                        "Warning: Failed to parse permission string '{}': {}",
                        p_str, e
                    );
                    None
                }
            })
            .collect();

        match authorize(
            &claims,
            allow_super_admin_auth,
            tenant_id_opt,
            parsed_permissions,
        ) {
            Ok(_) => Ok(()),
            Err((_status, message)) => Err(format!("Authorization failed: {}", message)),
        }
    }
}
