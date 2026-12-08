/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use proc_macro2::Ident;
use proc_macro2::TokenStream;
use quote::format_ident;
use quote::quote;
use syn::DeriveInput;
use syn::GenericParam;
use syn::Generics;
use syn::Lifetime;
use syn::Variant;
use syn::parse_macro_input;

/// Parses the input of a derive macro and expands it with `derive`, reporting an error as a
/// compile error.
pub(crate) fn expand(
    input: proc_macro::TokenStream,
    derive: impl FnOnce(&DeriveInput) -> syn::Result<TokenStream>,
) -> proc_macro::TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match derive(&input) {
        Ok(x) => x.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Splits generic parameters into lifetimes and type parameters. The derives add their own bounds
/// to the type parameters, so parameters that already have bounds are rejected.
pub(crate) fn generic_params(generics: &Generics) -> syn::Result<(Vec<&Lifetime>, Vec<&Ident>)> {
    let mut lifetimes = Vec::new();
    let mut ts = Vec::new();
    for param in &generics.params {
        match param {
            GenericParam::Lifetime(l) => lifetimes.push(&l.lifetime),
            GenericParam::Type(t) if t.bounds.is_empty() => ts.push(&t.ident),
            _ => {
                return Err(syn::Error::new_spanned(
                    param,
                    "Unsupported generic parameter",
                ));
            }
        }
    }
    Ok((lifetimes, ts))
}

/// Returns a pattern that matches `variant` of the enum `name` and binds its fields to
/// `{prefix}0`, `{prefix}1`, and so on, together with the bound variables. The pattern is braced,
/// which matches unit and tuple variants as well as struct variants.
pub(crate) fn variant_pattern(
    name: &Ident,
    variant: &Variant,
    prefix: &str,
) -> (TokenStream, Vec<Ident>) {
    let variant_name = &variant.ident;
    let members = variant.fields.members();
    let vars: Vec<_> = (0..variant.fields.len())
        .map(|i| format_ident!("{prefix}{i}"))
        .collect();
    (
        quote! { #name::#variant_name { #(#members: #vars),* } },
        vars,
    )
}
