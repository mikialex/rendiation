use proc_macro::TokenStream;
use syn::parse_macro_input;

mod shader_align;
mod shader_fn;
mod shader_name_marked;
mod shader_struct;
mod swizzle;
mod utils;
mod vertex;
use shader_fn::*;
use shader_name_marked::*;
use shader_struct::*;
use swizzle::*;
use vertex::*;

/// Mark the struct could be used as vertex input type in rendiation_shader_api
///
/// The struct's mem layout will generate the correct vertex buffer layout
/// and inject semantic shader value in rendiation_shader_api.
///
/// ## The memory layout should be compact
///
/// The fields are tightly packed attributes in the declaration order, so the rust layout must have
/// no padding, which is checked at compile time. The WebGPU vertex layout rules (the array stride is
/// a multiple of 4, the attribute offset is a multiple of `min(4, format size)`) are checked when
/// building the shader.
#[proc_macro_derive(ShaderVertex, attributes(semantic))]
pub fn derive_vertex(input: TokenStream) -> TokenStream {
  let input = parse_macro_input!(input as syn::DeriveInput);
  derive_vertex_impl(input).into()
}

/// Mark the struct could be expressed in rendiation_shader_api type API.
///
/// The implementation adds static struct meta info for reflection, and defines the shader api
/// instance types and convert methods for rendiation_shader_api usage.
///
/// - `#[shader_struct]`: for shader internal struct, which is not shared with host.
/// - `#[shader_struct(std140)]`: host shareable struct for uniform buffer (the WGSL uniform address
///   space layout).
/// - `#[shader_struct(std430)]`: host shareable struct for storage buffer (the WGSL storage address
///   space layout).
///
/// For the host shareable struct, the macro inserts correct paddings between fields, asserts the
/// rust layout at compile time, and attaches the rust layout to the struct meta info as the host
/// layout, so the shader side layout is always identical to the host data. The struct must be
/// `#[repr(C)]`, all fields must be public, and generic is not supported.
///
/// Note: some primitive types, like bool, Mat3<f32> have totally different memory layouts that we
/// can't insert padding into type itself. In this situation, the user should use their pre
/// converted type like Bool, Shader16PaddedMat3 instead of the original one. Theoretically we
/// could directly convert the field type, but we don't, because this will cause too many
/// confusions in users' code.
#[proc_macro_attribute]
pub fn shader_struct(args: TokenStream, input: TokenStream) -> TokenStream {
  let input = parse_macro_input!(input as syn::DeriveInput);
  shader_struct_attr_impl(args.into(), input).into()
}

/// Mark the function callable on the GPU side, auto-deduplicated by its unique name.
///
/// Calling `name(..)` emits a call of the shader function, defined in the module on its first
/// call. The macro also generates `name_inline(..)`, which expands the body at the call site
/// instead.
///
/// Every `let` binding in the function body and every parameter is automatically debug name
/// marked with its Rust variable name, same behavior as `shader_name_marked`.
#[proc_macro_attribute]
pub fn shader_fn(_args: TokenStream, input: TokenStream) -> TokenStream {
  shader_api_fn_impl(_args, input)
}

/// Mark every `let` binding in the function body with its Rust variable name, so the name shows
/// up in generated WGSL as debug labels for the underlying shader node.
///
/// The inserted mark is a no-op for non shader node values, only `Node<T>` bindings are really
/// named, in a best effort way. `shader_fn` already applies this marking to its body, applying
/// this attribute additionally on top of it is allowed but redundant, and if combined it must be
/// written on the outer side, because `shader_fn` expansion discards the other attributes on the
/// function.
#[proc_macro_attribute]
pub fn shader_name_marked(_args: TokenStream, input: TokenStream) -> TokenStream {
  shader_name_marked_impl(_args, input)
}

/// Internal use only, generate all the vector component selections and swizzles (`.x()`,
/// `.zyx()`, `.bgra()`, ...) on `Node<Vec2<T>>`, `Node<Vec3<T>>` and `Node<Vec4<T>>` in
/// rendiation_shader_api.
#[proc_macro]
pub fn impl_shader_swizzles(_input: TokenStream) -> TokenStream {
  impl_shader_swizzles_impl().into()
}
