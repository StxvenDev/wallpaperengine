use crate::{engine::Engine, selection::Choice};
use anyhow::Result;
use std::time::Instant;
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::WindowId,
};

struct Wallpaper {
    engine: Engine,
    error: Option<anyhow::Error>,
}

impl Wallpaper {
    fn handle(&mut self, events: &ActiveEventLoop, result: Result<()>) {
        if let Err(error) = result {
            self.error = Some(error);
            events.exit();
        }
    }
}

impl ApplicationHandler for Wallpaper {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        let result = self.engine.sync(events);
        self.handle(events, result);
    }
    fn user_event(&mut self, events: &ActiveEventLoop, _: ()) {
        events.exit();
    }
    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let result = self.engine.window_event(id, &event).map(|closed| {
            if closed {
                events.exit()
            }
        });
        self.handle(events, result);
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let result = self.engine.tick(events, Instant::now());
        self.handle(events, result);
        events.set_control_flow(
            self.engine
                .deadline()
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
        );
    }
}

pub fn run(choice: Choice) -> Result<()> {
    let engine = Engine::new(choice)?;
    let events = EventLoop::<()>::with_user_event().build()?;
    let proxy = events.create_proxy();
    ctrlc::set_handler(move || {
        let _ = proxy.send_event(());
    })?;
    let mut app = Wallpaper {
        engine,
        error: None,
    };
    events.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}
