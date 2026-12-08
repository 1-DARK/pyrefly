/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use quote::quote;
use quote::quote_spanned;
use syn::Data;
use syn::DeriveInput;
use syn::spanned::Spanned;

use crate::shared::expand;
use crate::shared::generic_params;
use crate::shared::variant_pattern;

pub(crate) fn derive_type_eq(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    expand(input, derive_type_eq_impl)
}

/// Combines comparisons with `&&`, where no comparisons mean the values are equal.
fn conjunction(comparisons: Vec<proc_macro2::TokenStream>) -> proc_macro2::TokenStream {
    if comparisons.is_empty() {
        quote! { true }
    } else {
        quote! { #(#comparisons)&&* }
    }
}

fn derive_type_eq_impl(input: &DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let name = &input.ident;
    let (lifetimes, ts) = generic_params(&input.generics)?;
    let type_eq = quote! { crate::equality::TypeEq };
    let type_eq_ctx = quote! { crate::equality::TypeEqCtx };
    let body = match &input.data {
        Data::Struct(data_struct) => conjunction(
            data_struct
                .fields
                .members()
                .map(|member| {
                    quote_spanned! { member.span() => #type_eq::type_eq(&self.#member, &other.#member, ctx) }
                })
                .collect(),
        ),
        Data::Enum(data_enum) => {
            let variants = data_enum.variants.iter().map(|variant| {
                let (lhs_pattern, lhs) = variant_pattern(name, variant, "lhs");
                let (rhs_pattern, rhs) = variant_pattern(name, variant, "rhs");
                let body = conjunction(
                    lhs.iter()
                        .zip(&rhs)
                        .map(|(lhs, rhs)| quote! { #type_eq::type_eq(#lhs, #rhs, ctx) })
                        .collect(),
                );
                quote_spanned! { variant.span() => (#lhs_pattern, #rhs_pattern) => #body }
            });
            quote! {
                match (self, other) {
                    #(#variants),*,
                    _ => false
                }
            }
        }
        _ => {
            return Err(syn::Error::new_spanned(
                input,
                "Can't deal with this type of data",
            ));
        }
    };
    let generics = input.generics.span();
    let generics_before = quote_spanned! { generics => < #(#lifetimes,)* #(#ts: #type_eq),* > };
    let generics_after = quote_spanned! { generics => < #(#lifetimes,)* #(#ts),* > };
    Ok(quote! {
        impl #generics_before #type_eq for #name #generics_after {
            fn type_eq(&self, other: &Self, ctx: &mut #type_eq_ctx) -> bool {
                #body
            }
        }
    })
}
