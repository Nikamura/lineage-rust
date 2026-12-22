//! Compiling pipelines without holding up the frame.
//!
//! A browser compiles the pipeline of `createRenderPipeline` before it draws anything else: a new shader in the middle of the
//! game stops the picture for a tenth of a second. `createRenderPipelineAsync` compiles on other threads, several at a time, but
//! wgpu has no call for it. So the descriptor wgpu makes for the browser is taken on its way there and given to that method.
//! When the pipeline is done, asking for it again the usual way is free: browsers return the live pipeline equal to it.

#[cfg(not(target_arch = "wasm32"))]
pub use native::Pipeline;
#[cfg(target_arch = "wasm32")]
pub use web::Pipeline;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    pub struct Pipeline(wgpu::RenderPipeline);

    impl Pipeline {
        pub fn start(_: &wgpu::Device, mut create: impl FnMut() -> wgpu::RenderPipeline) -> Self {
            Self(create())
        }

        pub fn get(&self) -> Option<&wgpu::RenderPipeline> {
            Some(&self.0)
        }

        pub fn compiled(&self) -> bool {
            true
        }
    }

    impl From<wgpu::RenderPipeline> for Pipeline {
        fn from(pipeline: wgpu::RenderPipeline) -> Self {
            Self(pipeline)
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use js_sys::{Function, Object, Promise, Reflect};
    use std::cell::RefCell;
    use std::rc::Rc;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;

    const CREATE: &str = "createRenderPipeline";
    const CREATE_ASYNC: &str = "createRenderPipelineAsync";

    pub enum Pipeline {
        /// The browser's pipeline once there is one, kept alive to be found again. An error takes its place, and is reported
        /// when the pipeline is created the usual way.
        Compiling(Rc<RefCell<Option<JsValue>>>),
        Ready(wgpu::RenderPipeline),
    }

    impl Pipeline {
        pub fn start(device: &wgpu::Device, mut create: impl FnMut() -> wgpu::RenderPipeline) -> Self {
            match compile(device, &mut create) {
                Some(result) => Self::Compiling(result),
                None => Self::Ready(create()),
            }
        }

        /// `None` while it is being compiled.
        pub fn get(&self) -> Option<&wgpu::RenderPipeline> {
            match self {
                Self::Compiling(_) => None,
                Self::Ready(pipeline) => Some(pipeline),
            }
        }

        /// Whether creating it takes no time any more.
        pub fn compiled(&self) -> bool {
            match self {
                Self::Compiling(result) => result.borrow().is_some(),
                Self::Ready(_) => true,
            }
        }
    }

    impl From<wgpu::RenderPipeline> for Pipeline {
        fn from(pipeline: wgpu::RenderPipeline) -> Self {
            Self::Ready(pipeline)
        }
    }

    fn compile(device: &wgpu::Device, create: &mut dyn FnMut() -> wgpu::RenderPipeline) -> Option<Rc<RefCell<Option<JsValue>>>> {
        let device: &Object = device.as_webgpu()?.unchecked_ref();
        let compile: Function = Reflect::get(device, &CREATE_ASYNC.into()).ok()?.dyn_into().ok()?;
        let descriptor = descriptor(device, create)?;
        let promise: Promise = compile.call1(device, &descriptor).ok()?.dyn_into().ok()?;
        let result = Rc::new(RefCell::new(None));
        let kept = result.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let pipeline = JsFuture::from(promise).await.unwrap_or_else(|error| error);
            *kept.borrow_mut() = Some(pipeline);
        });
        Some(result)
    }

    /// What wgpu asks the browser for in `create`, without the browser being asked: for that one call, the device has a method of
    /// its own in place of its class's.
    fn descriptor(device: &Object, create: &mut dyn FnMut() -> wgpu::RenderPipeline) -> Option<JsValue> {
        let taken = Rc::new(RefCell::new(None));
        let given = taken.clone();
        let take = Closure::<dyn FnMut(JsValue) -> JsValue>::new(move |descriptor| {
            *given.borrow_mut() = Some(descriptor);
            Object::new().into()
        });
        Reflect::set(device, &CREATE.into(), take.as_ref()).ok()?;
        drop(create());
        Reflect::delete_property(device, &CREATE.into()).ok()?;
        taken.take()
    }
}
