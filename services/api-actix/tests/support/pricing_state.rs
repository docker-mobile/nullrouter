use std::net::TcpListener;

use actix_web::{App, HttpServer, dev::ServerHandle, web};
use nullrouter_api::StateClient;
use nullrouter_state::StateStore;

pub struct PricingState {
    address: String,
    server: ServerHandle,
}

impl PricingState {
    pub fn start(store: StateStore) -> std::io::Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?.to_string();
        let server = HttpServer::new(move || {
            App::new()
                .app_data(web::Data::new(store.clone()))
                .configure(nullrouter_state::configure)
        })
        .workers(1)
        .listen(listener)?
        .run();
        let handle = server.handle();
        actix_rt::spawn(server);
        Ok(Self {
            address,
            server: handle,
        })
    }

    pub fn client(&self) -> StateClient {
        StateClient::new(&self.address)
    }
}

impl Drop for PricingState {
    fn drop(&mut self) {
        actix_rt::spawn(self.server.stop(false));
    }
}
