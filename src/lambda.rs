//! Ejecución en AWS Lambda (feature `runtime-lambda`).
//!
//! Entre invocaciones Lambda congela el proceso, y puede destruir el entorno sin avisar: un
//! exportador periódico perdería o retrasaría lo acumulado. Con `otel`, el runtime exporta las
//! métricas al terminar **cada** invocación, después de entregar la respuesta a Lambda: el
//! cliente no espera, aunque el tiempo del envío sí cuenta en la duración facturada.

use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use axum::Router;
use lambda_http::lambda_runtime::{
    LambdaInvocation, Runtime,
    layers::TracingLayer,
    tower::{Layer, Service},
};

/// Tarea que se ejecuta al terminar cada invocación.
pub(crate) type Flush = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// Atiende invocaciones de API Gateway HTTP API v2 de forma secuencial, como `lambda_http::run`.
pub(crate) async fn run(router: Router, flush: Option<Flush>) -> anyhow::Result<()> {
    let runtime = Runtime::new(lambda_http::Adapter::from(router));
    // La capa añadida en último lugar es la exterior: el envío queda dentro de la traza de la
    // invocación.
    let result = match flush {
        Some(flush) => {
            runtime
                .layer(AfterInvocation { hook: flush })
                .layer(TracingLayer::new())
                .run()
                .await
        }
        None => runtime.layer(TracingLayer::new()).run().await,
    };
    result.map_err(anyhow::Error::from_boxed)
}

/// Ejecuta `hook` cuando termina la invocación, también si ha fallado.
///
/// El servicio interno del runtime envía la respuesta (o el error) a la Runtime API antes de
/// completarse, así que el gancho corre con la respuesta ya entregada.
#[derive(Clone)]
struct AfterInvocation {
    hook: Flush,
}

impl<S> Layer<S> for AfterInvocation {
    type Service = AfterInvocationService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AfterInvocationService {
            inner,
            hook: self.hook.clone(),
        }
    }
}

struct AfterInvocationService<S> {
    inner: S,
    hook: Flush,
}

impl<S> Service<LambdaInvocation> for AfterInvocationService<S>
where
    S: Service<LambdaInvocation, Response = ()>,
    S::Future: 'static,
    S::Error: 'static,
{
    type Response = ();
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<(), S::Error>>>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, invocation: LambdaInvocation) -> Self::Future {
        let invocation = self.inner.call(invocation);
        let hook = self.hook.clone();
        Box::pin(async move {
            let result = invocation.await;
            hook().await;
            result
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use axum::body::Bytes;
    use lambda_http::{
        Context as InvocationContext, http,
        lambda_runtime::{
            Error,
            tower::{ServiceExt, service_fn},
        },
    };

    use super::*;

    fn invocation(request_id: &str) -> LambdaInvocation {
        let mut context = InvocationContext::default();
        context.request_id = request_id.to_owned();
        LambdaInvocation {
            parts: http::Response::new(()).into_parts().0,
            body: Bytes::new(),
            context,
        }
    }

    #[tokio::test]
    async fn hook_runs_after_each_invocation_completes_even_if_it_fails() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let inner = {
            let events = events.clone();
            service_fn(move |invocation: LambdaInvocation| {
                let events = events.clone();
                async move {
                    // Simula el envío de la respuesta a la Runtime API.
                    tokio::task::yield_now().await;
                    events
                        .lock()
                        .unwrap()
                        .push(format!("respuesta {}", invocation.context.request_id));
                    if invocation.context.request_id == "fallo" {
                        Err::<(), Error>("error del handler".into())
                    } else {
                        Ok(())
                    }
                }
            })
        };
        let hook: Flush = {
            let events = events.clone();
            Arc::new(move || {
                let events = events.clone();
                Box::pin(async move { events.lock().unwrap().push("envío".to_owned()) })
            })
        };
        let mut service = AfterInvocation { hook }.layer(inner);

        for request_id in ["ok", "fallo"] {
            let _ = service
                .ready()
                .await
                .unwrap()
                .call(invocation(request_id))
                .await;
        }

        assert_eq!(
            *events.lock().unwrap(),
            ["respuesta ok", "envío", "respuesta fallo", "envío"]
        );
    }
}
