//! Logging, tracing and metrics: one pipeline for all three signals.
//!
//! Everything is exported with OTLP (gRPC) to the OpenTelemetry collector,
//! which decides where the data goes (Tempo, Loki, Prometheus, ...). The
//! application does not know the backends and exposes no `/metrics` endpoint
//! on the internet-facing port.
//!
//! Configuration uses the standard OpenTelemetry variables, nothing is
//! hard-coded:
//!
//! | Variable | Meaning |
//! |---|---|
//! | `OTEL_SDK_DISABLED=true` | no export (only the console log) |
//! | `OTEL_EXPORTER_OTLP_ENDPOINT` | collector, default `http://localhost:4317` |
//! | `OTEL_SERVICE_NAME` | default `tcc-api` |
//! | `OTEL_RESOURCE_ATTRIBUTES` | extra resource attributes |
//! | `OTEL_TRACES_SAMPLER`, `OTEL_TRACES_SAMPLER_ARG` | sampling, e.g. `parentbased_traceidratio` / `0.1` |
//! | `OTEL_METRIC_EXPORT_INTERVAL` | milliseconds, default 60000 |
//! | `RUST_LOG` | log level, default `info` |
//! | `LOG_FORMAT=json\|text` | console format, default json in production |

pub mod http;
pub mod metrics;

use std::time::Duration;

use opentelemetry::{KeyValue, global};
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_sdk::{
    Resource, logs::SdkLoggerProvider, metrics::SdkMeterProvider,
    propagation::TraceContextPropagator, trace::SdkTracerProvider,
};
use tracing_subscriber::{
    EnvFilter, Layer, Registry, layer::SubscriberExt, util::SubscriberInitExt,
};

use crate::config::{Config, parse_bool};

/// Keeps the providers alive; `shutdown` flushes what is still buffered.
pub struct Telemetry {
    tracer: Option<SdkTracerProvider>,
    logger: Option<SdkLoggerProvider>,
    meter: Option<SdkMeterProvider>,
}

impl Telemetry {
    /// Installs the global subscriber, propagator and providers. Must be
    /// called inside the Tokio runtime (the exporters need it).
    pub fn init(config: &Config) -> Telemetry {
        let exporting = !std::env::var("OTEL_SDK_DISABLED")
            .map(|v| parse_bool(&v))
            .unwrap_or(false);

        let env_filter = || {
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info"))
                // the transport of the telemetry must not log about itself
                .add_directive("hyper=off".parse().unwrap())
                .add_directive("tonic=off".parse().unwrap())
                .add_directive("h2=off".parse().unwrap())
                .add_directive("opentelemetry=off".parse().unwrap())
        };

        let json = std::env::var("LOG_FORMAT")
            .map(|v| v.eq_ignore_ascii_case("json"))
            .unwrap_or(config.environment == crate::config::Environment::Production);
        global::set_text_map_propagator(TraceContextPropagator::new());

        if !exporting {
            Registry::default()
                .with(env_filter())
                .with(console_layer(json))
                .init();
            install_panic_hook();
            return Telemetry {
                tracer: None,
                logger: None,
                meter: None,
            };
        }

        let resource = resource(config);

        let tracer_provider = opentelemetry_otlp::SpanExporter::builder()
            .with_tonic()
            .build()
            .map(|exporter| {
                SdkTracerProvider::builder()
                    .with_batch_exporter(exporter)
                    .with_resource(resource.clone())
                    .build()
            })
            .map_err(|e| eprintln!("trace exporter could not be created: {e}"))
            .ok();

        let logger_provider = opentelemetry_otlp::LogExporter::builder()
            .with_tonic()
            .build()
            .map(|exporter| {
                SdkLoggerProvider::builder()
                    .with_batch_exporter(exporter)
                    .with_resource(resource.clone())
                    .build()
            })
            .map_err(|e| eprintln!("log exporter could not be created: {e}"))
            .ok();

        let meter_provider = opentelemetry_otlp::MetricExporter::builder()
            .with_tonic()
            .build()
            .map(|exporter| {
                SdkMeterProvider::builder()
                    .with_periodic_exporter(exporter)
                    .with_resource(resource.clone())
                    .build()
            })
            .map_err(|e| eprintln!("metric exporter could not be created: {e}"))
            .ok();

        if let Some(provider) = &tracer_provider {
            global::set_tracer_provider(provider.clone());
        }
        if let Some(provider) = &meter_provider {
            global::set_meter_provider(provider.clone());
        }

        let otel_traces = tracer_provider.as_ref().map(|provider| {
            use opentelemetry::trace::TracerProvider;
            tracing_opentelemetry::layer().with_tracer(provider.tracer("tcc-api"))
        });
        let otel_logs = logger_provider
            .as_ref()
            .map(OpenTelemetryTracingBridge::new);

        Registry::default()
            .with(env_filter())
            .with(otel_traces)
            .with(otel_logs)
            .with(console_layer(json))
            .init();
        install_panic_hook();

        Telemetry {
            tracer: tracer_provider,
            logger: logger_provider,
            meter: meter_provider,
        }
    }

    /// Flushes buffered spans, logs and metrics. Call after the server has
    /// stopped so that the last requests are not lost on a rolling update.
    pub fn shutdown(self) {
        let timeout = Duration::from_secs(5);
        if let Some(p) = self.tracer {
            let _ = p.shutdown_with_timeout(timeout);
        }
        if let Some(p) = self.meter {
            let _ = p.shutdown_with_timeout(timeout);
        }
        if let Some(p) = self.logger {
            let _ = p.shutdown_with_timeout(timeout);
        }
    }
}

/// The console layer. Generic over the subscriber it is stacked on, so the same
/// function serves both the exporting and the console-only setup.
fn console_layer<S>(json: bool) -> Box<dyn Layer<S> + Send + Sync>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    if json {
        tracing_subscriber::fmt::layer()
            .json()
            .with_current_span(false)
            .with_span_list(false)
            .boxed()
    } else {
        tracing_subscriber::fmt::layer().boxed()
    }
}

fn resource(config: &Config) -> Resource {
    let service_name = std::env::var("OTEL_SERVICE_NAME").unwrap_or_else(|_| "tcc-api".to_string());
    let instance = std::env::var("HOSTNAME").unwrap_or_else(|_| uuid::Uuid::new_v4().to_string());
    // The build pipeline can pass the git revision (`BUILD_REVISION`).
    let mut attributes = vec![
        KeyValue::new("service.version", env!("CARGO_PKG_VERSION")),
        KeyValue::new("service.instance.id", instance),
        KeyValue::new("deployment.environment.name", config.environment.as_str()),
    ];
    if let Ok(revision) = std::env::var("BUILD_REVISION") {
        attributes.push(KeyValue::new("vcs.ref.head.revision", revision));
    }
    Resource::builder()
        .with_service_name(service_name)
        .with_attributes(attributes)
        .build()
}

/// A panic in a task would otherwise only appear on stderr, outside of the
/// structured log.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".to_string());
        tracing::error!(
            event.name = "panic",
            panic.location = %location,
            panic.message = %message,
            "thread panicked"
        );
    }));
}
