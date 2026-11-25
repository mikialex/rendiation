//! The driver's pipeline cache ([`gpu::PipelineCache`]): the compiled machine code of the
//! pipelines, kept across runs by the caller.
//!
//! The cache is one opaque container for the whole device: every pipeline the device creates
//! after [`GPUDevice::install_driver_pipeline_cache`] goes through it, the driver looking the
//! pipeline up by its own hash of the shaders and states (a hit skips the compilation, a miss
//! compiles and adds the result). [`GPUDevice::driver_pipeline_cache_data`] exports the whole
//! container as one blob: the entries it was created with and the ones added since. Entries can
//! not be removed one by one; to drop stale ones, install a cache without the old data.
//!
//! The container is synchronized by the driver: pipelines can be created through it from many
//! threads at once.
//!
//! Only Vulkan implements it in wgpu ([`GPUDevice::driver_pipeline_cache_key`] is `None`
//! elsewhere). The storage is the caller's: this crate never reads or writes files.

use crate::*;

impl GPUDevice {
  /// The name the data of this device's driver pipeline cache can be stored under: the same
  /// for the same GPU and driver ([`gpu::util::pipeline_cache_key`]). `None` when the backend
  /// has no driver pipeline cache.
  pub fn driver_pipeline_cache_key(&self) -> Option<String> {
    gpu::util::pipeline_cache_key(&self.info().adaptor_info)
  }

  /// Creates the device's driver pipeline cache from `data` (a previous run's
  /// [`Self::driver_pipeline_cache_data`]; `None` starts it empty). Data made by another driver
  /// or wgpu version is dropped and the cache starts empty.
  ///
  /// Pipelines created before this are not in the cache. Returns false, and installs nothing,
  /// when the backend has no driver pipeline cache, the device lacks
  /// [`Features::PIPELINE_CACHE`], or a cache is installed already.
  ///
  /// # Safety
  ///
  /// `data` must have been returned by [`Self::driver_pipeline_cache_data`], see
  /// [`gpu::Device::create_pipeline_cache`].
  pub unsafe fn install_driver_pipeline_cache(&self, data: Option<&[u8]>) -> bool {
    let supported = self.driver_pipeline_cache_key().is_some()
      && self.features().contains(Features::PIPELINE_CACHE);
    if !supported || self.driver_pipeline_cache().is_some() {
      return false;
    }

    let cache = unsafe {
      self.create_pipeline_cache(&gpu::PipelineCacheDescriptor {
        label: Some("driver pipeline cache"),
        data,
        fallback: true,
      })
    };
    self.inner.driver_pipeline_cache.set(cache).is_ok()
  }

  /// The installed driver pipeline cache ([`Self::install_driver_pipeline_cache`]).
  pub fn driver_pipeline_cache(&self) -> Option<&gpu::PipelineCache> {
    self.inner.driver_pipeline_cache.get()
  }

  /// The whole driver pipeline cache as one blob, to be stored and given to
  /// [`Self::install_driver_pipeline_cache`] in a later run. `None` when no cache is installed.
  pub fn driver_pipeline_cache_data(&self) -> Option<Vec<u8>> {
    self.driver_pipeline_cache()?.get_data()
  }
}
