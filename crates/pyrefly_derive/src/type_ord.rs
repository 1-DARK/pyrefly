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

pub(crate) fn derive_type_ord(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    expand(input, derive_type_ord_impl)
}

/// Compare the pairs in order, returning the first ordering that is not `Equal`, like the derived
/// `Ord` does.
fn lexicographic(
    pairs: impl Iterator<Item = (proc_macro2::TokenStream, proc_macro2::TokenStream)>,
) -> proc_macro2::TokenStream {
    let type_ord = quote! { crate::type_ord::TypeOrd };
    let steps = pairs.map(|(lhs, rhs)| {
        quote! {
            match #type_ord::type_cmp(#lhs, #rhs, ctx) {
                ::std::cmp::Ordering::Equal => {}
                ord => return ord,
            }
        }
    });
    quote! { #(#steps)* ::std::cmp::Ordering::Equal }
}

fn derive_type_ord_impl(input: &DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let name = &input.ident;
    let (lifetimes, ts) = generic_params(&input.generics)?;
    let type_ord = quote! { crate::type_ord::TypeOrd };
    let type_ord_ctx = quote! { crate::type_ord::TypeOrdCtx };
    let generics = input.generics.span();
    let generics_before = quote_spanned! { generics => < #(#lifetimes,)* #(#ts: #type_ord),* > };
    let generics_after = quote_spanned! { generics => < #(#lifetimes,)* #(#ts),* > };
    let body = match &input.data {
        Data::Struct(data_struct) => lexicographic(
            data_struct
                .fields
                .members()
                .map(|member| (quote! { &self.#member }, quote! { &other.#member })),
        ),
        Data::Enum(data_enum) => {
            let indices = data_enum.variants.iter().enumerate().map(|(i, variant)| {
                let variant_name = &variant.ident;
                quote! { #name::#variant_name { .. } => #i }
            });
            let variants = data_enum.variants.iter().map(|variant| {
                let (lhs_pattern, lhs) = variant_pattern(name, variant, "lhs");
                let (rhs_pattern, rhs) = variant_pattern(name, variant, "rhs");
                let body = lexicographic(
                    lhs.iter()
                        .zip(&rhs)
                        .map(|(l, r)| (quote! { #l }, quote! { #r })),
                );
                quote_spanned! { variant.span() => (#lhs_pattern, #rhs_pattern) => { #body } }
            });
            quote! {
                match (self, other) {
                    #(#variants),*,
                    _ => {
                        fn variant_index #generics_before (x: &#name #generics_after) -> usize {
                            match x {
                                #(#indices),*
                            }
                        }
                        variant_index(self).cmp(&variant_index(other))
                    }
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
    Ok(quote! {
        impl #generics_before #type_ord for #name #generics_after {
            fn type_cmp(&self, other: &Self, ctx: &#type_ord_ctx) -> ::std::cmp::Ordering {
                #body
            }
        }
    })
}
