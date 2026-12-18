//! Static built-in routes with application-selected provider credentials.

use crate::engine;
use grida_fx_core::Error;
use grida_fx_core::routes::{Route, RouteTable};
use grida_fx_providers::clock::SystemClock;
use grida_fx_providers::live::{self, Network};
use grida_fx_providers::transport::http::{HttpConfig, HttpTransport};
use grida_fx_providers::transport::{Offline, Transport};
use grida_fx_providers::{Adapters, KeyName, Keys, Setup};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachedTransport {
    Host,
}

/// An exact installed route, with local credentials or an authorized host transport.
pub struct Native {
    route: Route,
    key: KeyName,
    keys: Keys,
    pub network: Network,
    host_mediated: bool,
}

impl Native {
    /// An exact installed route, without project or provider discovery.
    pub fn select(
        capability: &str,
        id: &str,
        credential: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, Error> {
        let mut routes = engine::builtin_routes()?;
        let Some(route) = routes
            .entries
            .shift_remove(&(capability.into(), id.to_owned()))
        else {
            return Ok(None);
        };
        let Some(key) = KeyName::of_provider(&route.provider) else {
            return Ok(None);
        };
        let value = credential(key.variable());
        let credential = value.as_deref().map(str::trim).filter(|value| {
            !value.is_empty()
                && value.len() <= 4096
                && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
        });
        let keys = match credential {
            Some(value) => Keys::from_pairs(&[(key, value)]),
            None => Keys::none(),
        };
        Ok(Some(Self {
            route,
            key,
            keys,
            network: Network::from_env(&engine::process_env),
            host_mediated: false,
        }))
    }

    pub fn select_bound(
        capability: &str,
        id: &str,
        credential: Option<String>,
        transport: Option<AttachedTransport>,
    ) -> Result<Option<Self>, Error> {
        if transport.is_none() {
            return Self::select(capability, id, &|_| credential.clone());
        }
        if credential.is_some() || capability != "video.generate" {
            return Ok(None);
        }
        Ok(Self::select(capability, id, &|_| None)?
            .filter(|native| {
                native.key == KeyName::OpenRouter
                    && native.route.contract["adapter"].as_str()
                        == Some(grida_fx_providers::openrouter::video::ADAPTER)
            })
            .map(|mut native| {
                native.host_mediated = true;
                native
            }))
    }

    pub fn is_host_mediated(&self) -> bool {
        self.host_mediated
    }

    pub fn routes(&self) -> RouteTable {
        let mut table = RouteTable::new();
        table.entries.insert(
            (self.route.capability.clone(), self.route.id()),
            self.route.clone(),
        );
        table
    }

    pub fn setup_missing(&self) -> Option<String> {
        (!self.host_mediated && self.keys.get(self.key).is_none()).then(|| self.key.missing())
    }

    /// Exposes only the selected adapter, using FX's ordinary provider registration and
    /// redaction on the provider's built-in endpoint.
    pub fn adapters(&self, live: bool) -> Result<Option<Adapters>, Error> {
        let transport: Arc<dyn Transport> = if live
            && !self.host_mediated
            && self.network == Network::On
            && self.setup_missing().is_none()
        {
            Arc::new(HttpTransport::new_direct(HttpConfig::default()).map_err(Error::internal)?)
        } else {
            Arc::new(Offline)
        };
        Ok(self.bind(transport))
    }

    pub(crate) fn bind(&self, transport: Arc<dyn Transport>) -> Option<Adapters> {
        let setup = Setup::new(transport, self.keys.clone(), Arc::new(SystemClock::new()));
        let setup = if self.host_mediated {
            setup.with_host_credential(self.key)
        } else {
            setup
        };
        let available = live::adapters(&setup);
        let serving = available.serving_contract(
            &self.route.capability,
            &self.route.provider,
            &self.route.contract,
        )?;
        let mut adapters = Adapters::new();
        adapters.register(
            &self.route.capability,
            &self.route.provider,
            serving.clone(),
        );
        Some(adapters)
    }
}

#[cfg(test)]
mod tests {
    use super::super::CAPABILITY;
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use grida_fx_providers::Sent;
    use grida_fx_providers::adapter::Adapter;
    use grida_fx_providers::testing::{CallBuilder, media};
    use grida_fx_providers::transport::HttpResponse;
    use grida_fx_providers::transport::replay::{Expect, ReplayTransport};
    use serde_json::json;

    #[tokio::test]
    async fn selected_builtin_uses_its_adapter_and_default_endpoint_with_only_its_key() {
        let id = "openai/gpt-image-2.5-sunburst@openrouter";
        let native = Native::select(CAPABILITY, id, &|name| match name {
            "OPENROUTER_API_KEY" => Some("synthetic-selected-key".into()),
            "OPENAI_API_KEY" => panic!("asked for an unselected provider's key"),
            "OPENROUTER_BASE_URL" => panic!("asked for an endpoint override"),
            _ => None,
        })
        .unwrap()
        .unwrap();
        let image = media::png(2, 2, None);
        let replay = Arc::new(ReplayTransport::new(vec![
            Expect::post_json(
                "https://openrouter.ai/api/v1/images",
                json!({
                    "model": "openai/gpt-image-2.5-sunburst",
                    "prompt": "Draw a lantern",
                    "n": 1,
                    "provider": {"allow_fallbacks": false, "options": {"openai": {"moderation": "low"}}},
                    "quality": "max",
                    "background": "auto"
                }),
            )
            .credential("authorization", "Bearer synthetic-selected-key")
            .reply(HttpResponse::json(
                200,
                &json!({"data":[{"b64_json": STANDARD.encode(&image)}], "usage":{"cost":0.01}}),
            )),
        ]));
        let adapters = native.bind(replay.clone()).unwrap();
        assert_eq!(
            adapters.served(),
            vec![(CAPABILITY.into(), "openrouter".into())]
        );
        let call = CallBuilder::new(CAPABILITY, id)
            .contract(native.route.contract.clone())
            .request(json!({"prompt": "Draw a lantern"}))
            .build();
        let Some(Adapter::Request(adapter)) = adapters.serving(&call.route) else {
            panic!("selected route was not registered");
        };
        let Sent::Answered(answer) = adapter.send(&call).await else {
            panic!("selected adapter did not deliver the synthetic image");
        };
        adapter.check(&call, &answer).unwrap();
        replay.assert_done();
    }
}
