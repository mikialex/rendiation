//! When wgpu used in web target, resource is not destroyed immediately when wgpu object dropped but
//! waiting for browser GC. If huge resource create and destroy in high frequency and due to the GC
//! uncertainty trigger time, huge memory will be consumed even OOM. In this case, we need to do
//! explicit destroy but not rely on wgpu's object drop to clean up resource.
//!
//! see https://github.com/gfx-rs/wgpu/issues/4092
//!
//! This feature is disabled on non-web target, because it will increase the resource lifetime a bit
//! that cause potential high peak memory usage in some case.

use std::mem::ManuallyDrop;

use crate::*;

pub trait ExplicitGPUResourceDestroy: 'static + Send + Sync {
  /// the implementation should count the actual wgpu destroy call
  fn destroy(&self, counters: &GPUCallCounters);
}

impl ExplicitGPUResourceDestroy for GPUBuffer {
  fn destroy(&self, counters: &GPUCallCounters) {
    counters.device.explicit_destroy.inc();
    self.gpu.destroy()
  }
}

impl ExplicitGPUResourceDestroy for GPURawTexture {
  fn destroy(&self, counters: &GPUCallCounters) {
    if self.is_external() {
      return;
    }
    counters.device.explicit_destroy.inc();
    self.gpu().destroy()
  }
}

impl ExplicitGPUResourceDestroy for RawSampler {
  fn destroy(&self, _: &GPUCallCounters) {
    // no op
  }
}
impl ExplicitGPUResourceDestroy for GPUTlasRaw {
  fn destroy(&self, _: &GPUCallCounters) {
    // no op
  }
}

#[derive(Clone)]
pub struct DeferExplicitDestroy {
  to_drop: Arc<RwLock<Vec<Box<dyn ExplicitGPUResourceDestroy>>>>,
  in_recording_command_buffer_count: Arc<RwLock<usize>>,
  counters: Arc<GPUCallCounters>,
}

impl DeferExplicitDestroy {
  pub(crate) fn new(counters: Arc<GPUCallCounters>) -> Self {
    Self {
      to_drop: Default::default(),
      in_recording_command_buffer_count: Default::default(),
      counters,
    }
  }

  pub fn new_command_buffer(&self) -> CommandBufferDeferExplicitDestroyFlusher {
    let mut count = self.in_recording_command_buffer_count.write();
    let count: &mut usize = &mut count;
    *count += 1;
    CommandBufferDeferExplicitDestroyFlusher {
      inner: self.clone(),
    }
  }

  pub fn new_resource<T: ExplicitGPUResourceDestroy>(&self, r: T) -> ResourceExplicitDestroy<T> {
    ResourceExplicitDestroy {
      resource: ManuallyDrop::new(r),
      #[cfg(target_family = "wasm")]
      defer_drop: self.clone(),
    }
  }
}

pub struct ResourceExplicitDestroy<T: ExplicitGPUResourceDestroy> {
  resource: ManuallyDrop<T>,
  #[cfg(target_family = "wasm")]
  defer_drop: DeferExplicitDestroy,
}

impl<T: ExplicitGPUResourceDestroy> Deref for ResourceExplicitDestroy<T> {
  type Target = T;

  fn deref(&self) -> &Self::Target {
    &self.resource
  }
}

impl<T: ExplicitGPUResourceDestroy> Drop for ResourceExplicitDestroy<T> {
  #[cfg(target_family = "wasm")]
  fn drop(&mut self) {
    let count = self.defer_drop.in_recording_command_buffer_count.read();
    let count: &usize = &count;
    let resource = unsafe { ManuallyDrop::take(&mut self.resource) };
    if *count != 0 {
      self.defer_drop.to_drop.write().push(Box::new(resource));
    } else {
      resource.destroy(&self.defer_drop.counters);
    }
  }

  #[cfg(not(target_family = "wasm"))]
  fn drop(&mut self) {
    let resource = unsafe { ManuallyDrop::take(&mut self.resource) };
    // note, not destroy, let wgpu do it
    drop(resource);
  }
}

pub struct CommandBufferDeferExplicitDestroyFlusher {
  inner: DeferExplicitDestroy,
}

impl Drop for CommandBufferDeferExplicitDestroyFlusher {
  fn drop(&mut self) {
    let mut count = self.inner.in_recording_command_buffer_count.write();
    let count: &mut usize = &mut count;
    *count -= 1;
    if *count == 0 {
      // we can safely flush here because the counter is protected by lock.
      let mut to_drop = self.inner.to_drop.write();
      for i in to_drop.drain(..) {
        i.destroy(&self.inner.counters);
      }
    }
  }
}
