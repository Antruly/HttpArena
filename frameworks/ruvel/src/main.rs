use ruvel::foundation::Application;
use tokio::net::TcpListener;

mod app;
mod bootstrap;
mod routes;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Instantiate application through bootstrap file
    let app = bootstrap::app().await;

    let tlsapp = Application::configure("")
        .with_routing(|router| {
            router.web(|route| {
                route.post("/echo", async move |_req| _req.body);
            });
        })
        .with_tls("/certs/server.crt", "/certs/server.key")?
        .create()
        .serve(TcpListener::bind("0.0.0.0:8081").await.unwrap());

    tokio::try_join!(app.handle_requests(), tlsapp);

    Ok(())
}
