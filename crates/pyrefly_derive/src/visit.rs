/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use proc_macro2::TokenStream;
use quote::quote;
use quote::quote_spanned;
use syn::Data;
use syn::DeriveInput;
use syn::spanned::Spanned;

use crate::shared::expand;
use crate::shared::generic_params;
use crate::shared::variant_pattern;

pub(crate) fn derive_visit(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    deriver(
        input,
        quote! { & },
        quote! { pyrefly_util::visit::Visit },
        quote! { visit },
        quote! { fn recurse<'a>(&'a self, f: &mut dyn FnMut(&'a To)) },
    )
}

pub(crate) fn derive_visit_mut(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    deriver(
        input,
        quote! { &mut },
        quote! { pyrefly_util::visit::VisitMut },
        quote! { visit_mut },
        quote! { fn recurse_mut(&mut self, f: &mut dyn FnMut(&mut To)) },
    )
}

fn deriver(
    input: proc_macro::TokenStream,
    reff: TokenStream,
    trait_name: TokenStream,
    method_name: TokenStream,
    signature: TokenStream,
) -> proc_macro::TokenStream {
    expand(input, |input| {
        derive_visit_impl(input, reff, trait_name, method_name, signature)
    })
}

fn derive_visit_impl(
    input: &DeriveInput,
    reff: TokenStream,
    trait_name: TokenStream,
    method_name: TokenStream,
    signature: TokenStream,
) -> syn::Result<proc_macro2::TokenStream> {
    let name = &input.ident;
    let (lifetimes, ts) = generic_params(&input.generics)?;
    let (body, types) = match &input.data {
        Data::Struct(data_struct) => {
            let members = data_struct.fields.members();
            (
                quote_spanned! { data_struct.fields.span() =>
                    #( #trait_name::#method_name(#reff self.#members, f); )*
                },
                data_struct.fields.iter().map(|x| &x.ty).collect::<Vec<_>>(),
            )
        }
        Data::Enum(data_enum) => {
            let variants = data_enum.variants.iter().map(|variant| {
                let (pattern, vars) = variant_pattern(name, variant, "x");
                quote_spanned! { variant.span() =>
                    #pattern => {
                        #( #trait_name::#method_name(#vars, f); )*
                    }
                }
            });
            (
                quote! {
                    match self {
                        #(#variants)*
                    }
                },
                data_enum
                    .variants
                    .iter()
                    .flat_map(|variant| variant.fields.iter().map(|x| &x.ty))
                    .collect(),
            )
        }
        _ => {
            return Err(syn::Error::new_spanned(
                input,
                "Can't deal with this type of data",
            ));
        }
    };
    Ok(quote! {
        impl <#(#lifetimes,)* To, #(#ts: #trait_name<To>),* > #trait_name<To> for #name < #(#lifetimes,)* #(#ts),* > where
            #(#types : #trait_name<To>,)*
         {
            const RECURSE_CONTAINS: bool = true;

            #signature {
                #body
            }
        }
    })
}
