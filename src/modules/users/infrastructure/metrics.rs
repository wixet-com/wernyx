//! Métricas de negocio del módulo de usuarios (ver `wx_api::guides::metrics`).
//!
//! Viven en `infrastructure/` porque el alta automática ocurre en el `UserResolver`, que
//! no pasa por un caso de uso. Las métricas registradas desde un caso de uso van en
//! `application/metrics.rs`.

use wx_api::opentelemetry::metrics::{Counter, Meter};

/// Instrumentos creados una vez en `build_app` y clonados en cada adaptador.
#[derive(Clone)]
pub struct UserMetrics {
    provisioned: Counter<u64>,
}

impl UserMetrics {
    /// `meter` se obtiene con `wx_api::metrics::meter("users")`.
    pub fn new(meter: &Meter) -> Self {
        Self {
            provisioned: meter
                .u64_counter("users.provisioned")
                .with_unit("{user}")
                .with_description("Cuentas locales creadas en el primer acceso de una identidad")
                .build(),
        }
    }

    /// Una identidad verificada sin cuenta local ha creado la suya. Ocurre dentro de
    /// cualquier petición autenticada, así que las métricas HTTP no lo distinguen.
    pub fn provisioned(&self) {
        self.provisioned.add(1, &[]);
    }
}
