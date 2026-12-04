//! Running on AWS Lambda (`runtime-lambda` feature).
//!
//! Between invocations Lambda freezes the process, and it may destroy the environment without
//! notice: a periodic exporter would lose or delay what has accumulated. With `otel`, the runtime
//! exports metrics at the end of **each** invocation, after handing the response to Lambda: the
//! client does not wait, although the export time does count toward the billed duration.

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

/// Task run at the end of each invocation.
pub(crate) type Flush = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// Handles API Gateway HTTP API v2 invocations sequentially, like `lambda_http::run`.
pub(crate) async fn run(router: Router, flush: Option<Flush>) -> anyhow::Result<()> {
    let runtime = Runtime::new(lambda_http::Adapter::from(router));
    // The last layer added is the outermost: the export stays inside the invocation's
    // trace.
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

/// Runs `hook` when the invocation ends, even if it failed.
///
/// The runtime's inner service sends the response (or the error) to the Runtime API before
/// completing, so the hook runs with the response already delivered.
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
                    // Simulates sending the response to the Runtime API.
                    tokio::task::yield_now().await;
                    events
                        .lock()
                        .unwrap()
                        .push(format!("response {}", invocation.context.request_id));
                    if invocation.context.request_id == "failure" {
                        Err::<(), Error>("handler error".into())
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
                Box::pin(async move { events.lock().unwrap().push("flush".to_owned()) })
            })
        };
        let mut service = AfterInvocation { hook }.layer(inner);

        for request_id in ["ok", "failure"] {
            let _ = service
                .ready()
                .await
                .unwrap()
                .call(invocation(request_id))
                .await;
        }

        assert_eq!(
            *events.lock().unwrap(),
            ["response ok", "flush", "response failure", "flush"]
        );
    }
}
