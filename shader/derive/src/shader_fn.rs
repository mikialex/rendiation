use crate::shader_name_marked::mark_all_lets_in_block;
use crate::*;

pub fn shader_api_fn_impl(_args: TokenStream, input: TokenStream) -> TokenStream {
  let mut func = parse_macro_input!(input as syn::ItemFn);
  *func.block = mark_all_lets_in_block(*func.block);

  let sig = &func.sig;
  let vis = &func.vis;
  let attrs = &func.attrs;
  let rt = &sig.output;
  let block = &func.block;

  // `name` calls the shader function, `name_inline` expands the body at the call site
  let inline_fn = quote::format_ident!("{}_inline", sig.ident);
  let mut inline_sig = sig.clone();
  inline_sig.ident = inline_fn.clone();

  let input_nodes: Vec<_> = sig
    .inputs
    .iter()
    .filter_map(|param| match param {
      syn::FnArg::Typed(param) => {
        let ident = match param.pat.as_ref() {
            syn::Pat::Ident(ident) => ident,
            _ => return None
        };
        Some((&ident.ident, &param.ty))
      },
      _ => None,
    })
    .map(|(name, ty)| {
      let node = quote::format_ident!("n_{}", name);
      let label = syn::LitStr::new(&name.to_string(), name.span());
      quote::quote! {
        let #node = builder.push_fn_parameter::<<#ty as rendiation_shader_api::ProcMacroNodeHelper>::NodeType>();
        rendiation_shader_api::DebugLabelMarkExt::mark_label(&#node, #label);
      }
    })
    .collect();

  let names: Vec<_> = sig
    .inputs
    .iter()
    .filter_map(|param| match param {
      syn::FnArg::Typed(param) => match param.pat.as_ref() {
        syn::Pat::Ident(ident) => Some(&ident.ident),
        _ => None,
      },
      _ => None,
    })
    .map(|name| {
      let name = quote::format_ident!("n_{}", name);
      quote::quote! { #name, }
    })
    .collect();

  let rt_type = match rt {
    syn::ReturnType::Default => {
      return syn::Error::new_spanned(sig, "the shader function must return a value")
        .to_compile_error()
        .into();
    }
    syn::ReturnType::Type(_, ty) => {
      quote::quote! { <#ty as rendiation_shader_api::ProcMacroNodeHelper>::NodeType }
    }
  };

  let real_input_call: Vec<_> = sig
    .inputs
    .iter()
    .filter_map(|param| match param {
      syn::FnArg::Typed(param) => match param.pat.as_ref() {
        syn::Pat::Ident(ident) => Some(&ident.ident),
        _ => None,
      },
      _ => None,
    })
    .map(|name| {
      quote::quote! { #name.handle(), }
    })
    .collect();

  quote::quote! {
    #(#attrs)*
    #vis #sig {
      let unique_name = std::any::type_name_of_val(&#inline_fn);
      let unique_name = unique_name.strip_suffix("_inline").unwrap_or(unique_name).to_string();
      let f_meta = get_shader_fn::<#rt_type>(unique_name).or_define(|builder|{
         #(#input_nodes)*
          let r = #inline_fn(#(#names)*);
          builder.do_return(r);
      });

      unsafe { shader_fn_call(f_meta.inner.clone(), vec![#(#real_input_call)*]).into_node() }
    }
    #(#attrs)*
    #vis #inline_sig #block
  }
  .into()
}
