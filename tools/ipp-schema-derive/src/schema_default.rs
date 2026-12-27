use quote::quote;
use syn::{Data, DeriveInput, Expr, Fields};

pub(super) fn expand(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let name = input.ident;
    let Data::Struct(data) = input.data else {
        return Err(syn::Error::new_spanned(name, "expected a struct"));
    };
    let Fields::Named(fields) = data.fields else {
        return Err(syn::Error::new_spanned(name, "expected named fields"));
    };

    let mut initializers = Vec::new();
    for field in fields.named {
        let ident = field.ident;
        let mut attrs = field
            .attrs
            .iter()
            .filter(|a| a.path().is_ident("default_value"));
        let value = match attrs.next() {
            Some(attr) => attr.parse_args::<Expr>()?,
            None => syn::parse_quote!(::core::default::Default::default()),
        };
        if let Some(extra) = attrs.next() {
            return Err(syn::Error::new_spanned(extra, "duplicate default_value"));
        }
        initializers.push(quote! { #ident: #value });
    }

    let (params, args, bounds) = input.generics.split_for_impl();
    Ok(quote! {
        impl #params ::core::default::Default for #name #args #bounds {
            fn default() -> Self {
                Self { #(#initializers,)* }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn ambiguous_defaults_are_rejected() {
        let input = syn::parse_quote! {
            struct Component {
                #[default_value(1.0)]
                #[default_value(2.0)]
                scale: f32,
            }
        };
        let error = super::expand(input).unwrap_err();
        assert_eq!(error.to_string(), "duplicate default_value");
    }
}
