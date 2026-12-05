use proc_macro2::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::spanned::Spanned;
use syn::{Fields, ItemStruct, LitStr, Meta, Token};

use crate::model::{Column, snake_case};
use crate::syntax;

/// `#[view(name = "..")]`.
pub(crate) struct Options {
    name: Option<LitStr>,
}

impl Parse for Options {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut name = None;
        for option in syn::punctuated::Punctuated::<Meta, Token![,]>::parse_terminated(input)? {
            let Meta::NameValue(option) = option else {
                return Err(syn::Error::new_spanned(option, "`#[view]` takes `name`"));
            };
            if !option.path.is_ident("name") {
                return Err(syn::Error::new_spanned(&option.path, "`#[view]` takes `name`"));
            }
            if name.is_some() {
                return Err(syn::Error::new_spanned(&option.path, "`name` is given twice"));
            }
            name = Some(syntax::string(&option.value, "name")?);
        }

        Ok(Self { name })
    }
}

pub(crate) fn expand(options: Options, mut item: ItemStruct) -> syn::Result<TokenStream> {
    crate::without_generics(&item.generics, "`#[view]` requires a struct")?;
    let Fields::Named(fields) = &mut item.fields else {
        return Err(syn::Error::new_spanned(
            &item.ident,
            "`#[view]` requires a struct with named fields",
        ));
    };
    let name = &item.ident;
    let vis = &item.vis;
    let table = options
        .name
        .unwrap_or_else(|| LitStr::new(&snake_case(&name.to_string()), name.span()));
    let columns = fields
        .named
        .iter_mut()
        .map(Column::of)
        .collect::<syn::Result<Vec<_>>>()?;
    if let Some(key) = columns.iter().find(|column| column.is_key) {
        return Err(syn::Error::new_spanned(
            &key.ident,
            "a view has no key; `#[key]` goes on a model's field",
        ));
    }
    let renamed = columns
        .iter()
        .find(|column| column.ident.unraw() != column.name.value());
    if let Some(renamed) = renamed {
        return Err(syn::Error::new_spanned(
            &renamed.ident,
            "a view's column has the name of its field, which `db::select_as!` selects it under",
        ));
    }

    let laravel = quote!(::laravel::model);
    let column_names = format_ident!("__{}_columns", snake_case(&name.to_string()));
    let idents: Vec<_> = columns.iter().map(|column| &column.ident).collect();
    // In the order `db::select_as!` selects them, since a union matches columns by position.
    let mut names: Vec<_> = columns.iter().map(|column| &column.name).collect();
    names.sort_by_key(|name| name.value());
    let decoded = columns
        .iter()
        .map(|Column { ident, ty, name, .. }| quote_spanned!(ty.span()=> #ident: __laravel_row.try_get::<#ty>(#name)?));
    let constants = columns.iter().map(|Column { ident, ty, name, .. }| {
        let lint = ident.unraw().to_string().chars().any(char::is_lowercase).then(
            || quote!(#[expect(non_upper_case_globals, reason = "a column's constant is named after its field")]),
        );
        let doc = format!("The `{}` column of `{}`.", name.value(), table.value());
        quote_spanned! {ty.span()=>
            #[doc = #doc]
            #lint
            #vis const #ident: #laravel::Column<Self, #ty, #column_names::#ident> = #laravel::Column::__new(
                #table,
                #name,
                |__laravel_row| &__laravel_row.#ident,
                |__laravel_row| &mut __laravel_row.#ident,
            );
        }
    });

    Ok(quote! {
        #[doc(hidden)]
        #[allow(non_camel_case_types, unreachable_pub, reason = "each type is named after its field")]
        #vis mod #column_names {
            #(
                #[derive(Debug)]
                pub struct #idents;

                impl ::laravel::db::typed::ColumnMarker for #idents {}
            )*
        }

        impl ::laravel::db::typed::TableFacts for #name {}

        #(
            impl ::laravel::db::typed::GroupName<#name> for #column_names::#idents {
                type Group = ::laravel::db::typed::Col<#name, #column_names::#idents>;
            }
        )*

        #item

        impl ::laravel::db::FromRow for #name {
            fn from_row(__laravel_row: &::laravel::db::AnyRow) -> ::laravel::Result<Self> {
                ::core::result::Result::Ok(Self { #(#decoded),* })
            }
        }

        impl #laravel::View for #name {
            const NAME: &'static str = #table;
            const __COLUMNS: &'static [&'static str] = &[#(#names),*];
        }

        impl #name {
            #(#constants)*

            /// The view's own rows, which only the query of a recursive view reads.
            #vis fn itself() -> #laravel::ViewTable<Self> {
                #laravel::ViewTable::__itself()
            }
        }
    })
}
