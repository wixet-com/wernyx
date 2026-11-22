// This file was generated with `cornucopia`. Do not modify.

#[derive(Debug)]
pub struct CreateProductParams<T1: crate::StringSql, T2: crate::StringSql> {
    pub user_id: uuid::Uuid,
    pub name: T1,
    pub description: T2,
}
#[derive(Clone, Copy, Debug)]
pub struct DeleteProductByIdParams {
    pub id: uuid::Uuid,
    pub user_id: uuid::Uuid,
}
#[derive(Debug)]
pub struct ListProductsByIdAscParams<T1: crate::StringSql> {
    pub user_id: uuid::Uuid,
    pub filter_name: T1,
    pub has_after: bool,
    pub after_id: uuid::Uuid,
    pub page_limit: i64,
}
#[derive(Debug)]
pub struct ListProductsByIdDescParams<T1: crate::StringSql> {
    pub user_id: uuid::Uuid,
    pub filter_name: T1,
    pub has_after: bool,
    pub after_id: uuid::Uuid,
    pub page_limit: i64,
}
#[derive(Debug)]
pub struct ListProductsByNameAscParams<T1: crate::StringSql, T2: crate::StringSql> {
    pub user_id: uuid::Uuid,
    pub filter_name: T1,
    pub has_after: bool,
    pub after_name: T2,
    pub after_id: uuid::Uuid,
    pub page_limit: i64,
}
#[derive(Debug)]
pub struct ListProductsByNameDescParams<T1: crate::StringSql, T2: crate::StringSql> {
    pub user_id: uuid::Uuid,
    pub filter_name: T1,
    pub has_after: bool,
    pub after_name: T2,
    pub after_id: uuid::Uuid,
    pub page_limit: i64,
}
#[derive(Debug, Clone, PartialEq)]
pub struct CreateProduct {
    pub id: uuid::Uuid,
    pub user_id: uuid::Uuid,
    pub name: String,
    pub description: String,
}
pub struct CreateProductBorrowed<'a> {
    pub id: uuid::Uuid,
    pub user_id: uuid::Uuid,
    pub name: &'a str,
    pub description: &'a str,
}
impl<'a> From<CreateProductBorrowed<'a>> for CreateProduct {
    fn from(
        CreateProductBorrowed {
            id,
            user_id,
            name,
            description,
        }: CreateProductBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            user_id,
            name: name.into(),
            description: description.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct ListProductsByIdAsc {
    pub id: uuid::Uuid,
    pub user_id: uuid::Uuid,
    pub name: String,
    pub description: String,
}
pub struct ListProductsByIdAscBorrowed<'a> {
    pub id: uuid::Uuid,
    pub user_id: uuid::Uuid,
    pub name: &'a str,
    pub description: &'a str,
}
impl<'a> From<ListProductsByIdAscBorrowed<'a>> for ListProductsByIdAsc {
    fn from(
        ListProductsByIdAscBorrowed {
            id,
            user_id,
            name,
            description,
        }: ListProductsByIdAscBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            user_id,
            name: name.into(),
            description: description.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct ListProductsByIdDesc {
    pub id: uuid::Uuid,
    pub user_id: uuid::Uuid,
    pub name: String,
    pub description: String,
}
pub struct ListProductsByIdDescBorrowed<'a> {
    pub id: uuid::Uuid,
    pub user_id: uuid::Uuid,
    pub name: &'a str,
    pub description: &'a str,
}
impl<'a> From<ListProductsByIdDescBorrowed<'a>> for ListProductsByIdDesc {
    fn from(
        ListProductsByIdDescBorrowed {
            id,
            user_id,
            name,
            description,
        }: ListProductsByIdDescBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            user_id,
            name: name.into(),
            description: description.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct ListProductsByNameAsc {
    pub id: uuid::Uuid,
    pub user_id: uuid::Uuid,
    pub name: String,
    pub description: String,
}
pub struct ListProductsByNameAscBorrowed<'a> {
    pub id: uuid::Uuid,
    pub user_id: uuid::Uuid,
    pub name: &'a str,
    pub description: &'a str,
}
impl<'a> From<ListProductsByNameAscBorrowed<'a>> for ListProductsByNameAsc {
    fn from(
        ListProductsByNameAscBorrowed {
            id,
            user_id,
            name,
            description,
        }: ListProductsByNameAscBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            user_id,
            name: name.into(),
            description: description.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct ListProductsByNameDesc {
    pub id: uuid::Uuid,
    pub user_id: uuid::Uuid,
    pub name: String,
    pub description: String,
}
pub struct ListProductsByNameDescBorrowed<'a> {
    pub id: uuid::Uuid,
    pub user_id: uuid::Uuid,
    pub name: &'a str,
    pub description: &'a str,
}
impl<'a> From<ListProductsByNameDescBorrowed<'a>> for ListProductsByNameDesc {
    fn from(
        ListProductsByNameDescBorrowed {
            id,
            user_id,
            name,
            description,
        }: ListProductsByNameDescBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            user_id,
            name: name.into(),
            description: description.into(),
        }
    }
}
use crate::client::async_::GenericClient;
use futures::{self, StreamExt, TryStreamExt};
pub struct CreateProductQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor: fn(&tokio_postgres::Row) -> Result<CreateProductBorrowed, tokio_postgres::Error>,
    mapper: fn(CreateProductBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> CreateProductQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(CreateProductBorrowed) -> R,
    ) -> CreateProductQuery<'c, 'a, 's, C, R, N> {
        CreateProductQuery {
            client: self.client,
            params: self.params,
            query: self.query,
            cached: self.cached,
            extractor: self.extractor,
            mapper,
        }
    }
    pub async fn one(self) -> Result<T, tokio_postgres::Error> {
        let row =
            crate::client::async_::one(self.client, self.query, &self.params, self.cached).await?;
        Ok((self.mapper)((self.extractor)(&row)?))
    }
    pub async fn all(self) -> Result<Vec<T>, tokio_postgres::Error> {
        self.iter().await?.try_collect().await
    }
    pub async fn opt(self) -> Result<Option<T>, tokio_postgres::Error> {
        let opt_row =
            crate::client::async_::opt(self.client, self.query, &self.params, self.cached).await?;
        Ok(opt_row
            .map(|row| {
                let extracted = (self.extractor)(&row)?;
                Ok((self.mapper)(extracted))
            })
            .transpose()?)
    }
    pub async fn iter(
        self,
    ) -> Result<
        impl futures::Stream<Item = Result<T, tokio_postgres::Error>> + 'c,
        tokio_postgres::Error,
    > {
        let stream = crate::client::async_::raw(
            self.client,
            self.query,
            crate::slice_iter(&self.params),
            self.cached,
        )
        .await?;
        let mapped = stream
            .map(move |res| {
                res.and_then(|row| {
                    let extracted = (self.extractor)(&row)?;
                    Ok((self.mapper)(extracted))
                })
            })
            .into_stream();
        Ok(mapped)
    }
}
pub struct ListProductsByIdAscQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor:
        fn(&tokio_postgres::Row) -> Result<ListProductsByIdAscBorrowed, tokio_postgres::Error>,
    mapper: fn(ListProductsByIdAscBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> ListProductsByIdAscQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(ListProductsByIdAscBorrowed) -> R,
    ) -> ListProductsByIdAscQuery<'c, 'a, 's, C, R, N> {
        ListProductsByIdAscQuery {
            client: self.client,
            params: self.params,
            query: self.query,
            cached: self.cached,
            extractor: self.extractor,
            mapper,
        }
    }
    pub async fn one(self) -> Result<T, tokio_postgres::Error> {
        let row =
            crate::client::async_::one(self.client, self.query, &self.params, self.cached).await?;
        Ok((self.mapper)((self.extractor)(&row)?))
    }
    pub async fn all(self) -> Result<Vec<T>, tokio_postgres::Error> {
        self.iter().await?.try_collect().await
    }
    pub async fn opt(self) -> Result<Option<T>, tokio_postgres::Error> {
        let opt_row =
            crate::client::async_::opt(self.client, self.query, &self.params, self.cached).await?;
        Ok(opt_row
            .map(|row| {
                let extracted = (self.extractor)(&row)?;
                Ok((self.mapper)(extracted))
            })
            .transpose()?)
    }
    pub async fn iter(
        self,
    ) -> Result<
        impl futures::Stream<Item = Result<T, tokio_postgres::Error>> + 'c,
        tokio_postgres::Error,
    > {
        let stream = crate::client::async_::raw(
            self.client,
            self.query,
            crate::slice_iter(&self.params),
            self.cached,
        )
        .await?;
        let mapped = stream
            .map(move |res| {
                res.and_then(|row| {
                    let extracted = (self.extractor)(&row)?;
                    Ok((self.mapper)(extracted))
                })
            })
            .into_stream();
        Ok(mapped)
    }
}
pub struct ListProductsByIdDescQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor:
        fn(&tokio_postgres::Row) -> Result<ListProductsByIdDescBorrowed, tokio_postgres::Error>,
    mapper: fn(ListProductsByIdDescBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> ListProductsByIdDescQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(ListProductsByIdDescBorrowed) -> R,
    ) -> ListProductsByIdDescQuery<'c, 'a, 's, C, R, N> {
        ListProductsByIdDescQuery {
            client: self.client,
            params: self.params,
            query: self.query,
            cached: self.cached,
            extractor: self.extractor,
            mapper,
        }
    }
    pub async fn one(self) -> Result<T, tokio_postgres::Error> {
        let row =
            crate::client::async_::one(self.client, self.query, &self.params, self.cached).await?;
        Ok((self.mapper)((self.extractor)(&row)?))
    }
    pub async fn all(self) -> Result<Vec<T>, tokio_postgres::Error> {
        self.iter().await?.try_collect().await
    }
    pub async fn opt(self) -> Result<Option<T>, tokio_postgres::Error> {
        let opt_row =
            crate::client::async_::opt(self.client, self.query, &self.params, self.cached).await?;
        Ok(opt_row
            .map(|row| {
                let extracted = (self.extractor)(&row)?;
                Ok((self.mapper)(extracted))
            })
            .transpose()?)
    }
    pub async fn iter(
        self,
    ) -> Result<
        impl futures::Stream<Item = Result<T, tokio_postgres::Error>> + 'c,
        tokio_postgres::Error,
    > {
        let stream = crate::client::async_::raw(
            self.client,
            self.query,
            crate::slice_iter(&self.params),
            self.cached,
        )
        .await?;
        let mapped = stream
            .map(move |res| {
                res.and_then(|row| {
                    let extracted = (self.extractor)(&row)?;
                    Ok((self.mapper)(extracted))
                })
            })
            .into_stream();
        Ok(mapped)
    }
}
pub struct ListProductsByNameAscQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor:
        fn(&tokio_postgres::Row) -> Result<ListProductsByNameAscBorrowed, tokio_postgres::Error>,
    mapper: fn(ListProductsByNameAscBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> ListProductsByNameAscQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(ListProductsByNameAscBorrowed) -> R,
    ) -> ListProductsByNameAscQuery<'c, 'a, 's, C, R, N> {
        ListProductsByNameAscQuery {
            client: self.client,
            params: self.params,
            query: self.query,
            cached: self.cached,
            extractor: self.extractor,
            mapper,
        }
    }
    pub async fn one(self) -> Result<T, tokio_postgres::Error> {
        let row =
            crate::client::async_::one(self.client, self.query, &self.params, self.cached).await?;
        Ok((self.mapper)((self.extractor)(&row)?))
    }
    pub async fn all(self) -> Result<Vec<T>, tokio_postgres::Error> {
        self.iter().await?.try_collect().await
    }
    pub async fn opt(self) -> Result<Option<T>, tokio_postgres::Error> {
        let opt_row =
            crate::client::async_::opt(self.client, self.query, &self.params, self.cached).await?;
        Ok(opt_row
            .map(|row| {
                let extracted = (self.extractor)(&row)?;
                Ok((self.mapper)(extracted))
            })
            .transpose()?)
    }
    pub async fn iter(
        self,
    ) -> Result<
        impl futures::Stream<Item = Result<T, tokio_postgres::Error>> + 'c,
        tokio_postgres::Error,
    > {
        let stream = crate::client::async_::raw(
            self.client,
            self.query,
            crate::slice_iter(&self.params),
            self.cached,
        )
        .await?;
        let mapped = stream
            .map(move |res| {
                res.and_then(|row| {
                    let extracted = (self.extractor)(&row)?;
                    Ok((self.mapper)(extracted))
                })
            })
            .into_stream();
        Ok(mapped)
    }
}
pub struct ListProductsByNameDescQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor:
        fn(&tokio_postgres::Row) -> Result<ListProductsByNameDescBorrowed, tokio_postgres::Error>,
    mapper: fn(ListProductsByNameDescBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> ListProductsByNameDescQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(ListProductsByNameDescBorrowed) -> R,
    ) -> ListProductsByNameDescQuery<'c, 'a, 's, C, R, N> {
        ListProductsByNameDescQuery {
            client: self.client,
            params: self.params,
            query: self.query,
            cached: self.cached,
            extractor: self.extractor,
            mapper,
        }
    }
    pub async fn one(self) -> Result<T, tokio_postgres::Error> {
        let row =
            crate::client::async_::one(self.client, self.query, &self.params, self.cached).await?;
        Ok((self.mapper)((self.extractor)(&row)?))
    }
    pub async fn all(self) -> Result<Vec<T>, tokio_postgres::Error> {
        self.iter().await?.try_collect().await
    }
    pub async fn opt(self) -> Result<Option<T>, tokio_postgres::Error> {
        let opt_row =
            crate::client::async_::opt(self.client, self.query, &self.params, self.cached).await?;
        Ok(opt_row
            .map(|row| {
                let extracted = (self.extractor)(&row)?;
                Ok((self.mapper)(extracted))
            })
            .transpose()?)
    }
    pub async fn iter(
        self,
    ) -> Result<
        impl futures::Stream<Item = Result<T, tokio_postgres::Error>> + 'c,
        tokio_postgres::Error,
    > {
        let stream = crate::client::async_::raw(
            self.client,
            self.query,
            crate::slice_iter(&self.params),
            self.cached,
        )
        .await?;
        let mapped = stream
            .map(move |res| {
                res.and_then(|row| {
                    let extracted = (self.extractor)(&row)?;
                    Ok((self.mapper)(extracted))
                })
            })
            .into_stream();
        Ok(mapped)
    }
}
pub struct CreateProductStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn create_product() -> CreateProductStmt {
    CreateProductStmt(
        "INSERT INTO products (user_id, name, description) VALUES ($1, $2, $3) RETURNING id, user_id, name, description",
        None,
    )
}
impl CreateProductStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub fn bind<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql>(
        &'s self,
        client: &'c C,
        user_id: &'a uuid::Uuid,
        name: &'a T1,
        description: &'a T2,
    ) -> CreateProductQuery<'c, 'a, 's, C, CreateProduct, 3> {
        CreateProductQuery {
            client,
            params: [user_id, name, description],
            query: self.0,
            cached: self.1.as_ref(),
            extractor:
                |row: &tokio_postgres::Row| -> Result<CreateProductBorrowed, tokio_postgres::Error> {
                    Ok(CreateProductBorrowed {
                        id: row.try_get(0)?,
                        user_id: row.try_get(1)?,
                        name: row.try_get(2)?,
                        description: row.try_get(3)?,
                    })
                },
            mapper: |it| CreateProduct::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        CreateProductParams<T1, T2>,
        CreateProductQuery<'c, 'a, 's, C, CreateProduct, 3>,
        C,
    > for CreateProductStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a CreateProductParams<T1, T2>,
    ) -> CreateProductQuery<'c, 'a, 's, C, CreateProduct, 3> {
        self.bind(client, &params.user_id, &params.name, &params.description)
    }
}
pub struct DeleteProductByIdStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn delete_product_by_id() -> DeleteProductByIdStmt {
    DeleteProductByIdStmt("DELETE FROM products WHERE id = $1 AND user_id = $2", None)
}
impl DeleteProductByIdStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub async fn bind<'c, 'a, 's, C: GenericClient>(
        &'s self,
        client: &'c C,
        id: &'a uuid::Uuid,
        user_id: &'a uuid::Uuid,
    ) -> Result<u64, tokio_postgres::Error> {
        client.execute(self.0, &[id, user_id]).await
    }
}
impl<'a, C: GenericClient + Send + Sync>
    crate::client::async_::Params<
        'a,
        'a,
        'a,
        DeleteProductByIdParams,
        std::pin::Pin<
            Box<dyn futures::Future<Output = Result<u64, tokio_postgres::Error>> + Send + 'a>,
        >,
        C,
    > for DeleteProductByIdStmt
{
    fn params(
        &'a self,
        client: &'a C,
        params: &'a DeleteProductByIdParams,
    ) -> std::pin::Pin<
        Box<dyn futures::Future<Output = Result<u64, tokio_postgres::Error>> + Send + 'a>,
    > {
        Box::pin(self.bind(client, &params.id, &params.user_id))
    }
}
pub struct ListProductsByIdAscStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn list_products_by_id_asc() -> ListProductsByIdAscStmt {
    ListProductsByIdAscStmt(
        "WITH filtered AS NOT MATERIALIZED ( SELECT id, user_id, name, description FROM products WHERE user_id = $1 AND strpos(lower(name), lower($2::text)) > 0 ) SELECT id, user_id, name, description FROM ( (SELECT * FROM filtered WHERE $3::boolean AND id > $4::uuid ORDER BY id ASC LIMIT $5::bigint) UNION ALL (SELECT * FROM filtered WHERE NOT $3::boolean ORDER BY id ASC LIMIT $5::bigint) ) page ORDER BY id ASC",
        None,
    )
}
impl ListProductsByIdAscStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub fn bind<'c, 'a, 's, C: GenericClient, T1: crate::StringSql>(
        &'s self,
        client: &'c C,
        user_id: &'a uuid::Uuid,
        filter_name: &'a T1,
        has_after: &'a bool,
        after_id: &'a uuid::Uuid,
        page_limit: &'a i64,
    ) -> ListProductsByIdAscQuery<'c, 'a, 's, C, ListProductsByIdAsc, 5> {
        ListProductsByIdAscQuery {
            client,
            params: [user_id, filter_name, has_after, after_id, page_limit],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<ListProductsByIdAscBorrowed, tokio_postgres::Error> {
                Ok(ListProductsByIdAscBorrowed {
                    id: row.try_get(0)?,
                    user_id: row.try_get(1)?,
                    name: row.try_get(2)?,
                    description: row.try_get(3)?,
                })
            },
            mapper: |it| ListProductsByIdAsc::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        ListProductsByIdAscParams<T1>,
        ListProductsByIdAscQuery<'c, 'a, 's, C, ListProductsByIdAsc, 5>,
        C,
    > for ListProductsByIdAscStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a ListProductsByIdAscParams<T1>,
    ) -> ListProductsByIdAscQuery<'c, 'a, 's, C, ListProductsByIdAsc, 5> {
        self.bind(
            client,
            &params.user_id,
            &params.filter_name,
            &params.has_after,
            &params.after_id,
            &params.page_limit,
        )
    }
}
pub struct ListProductsByIdDescStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn list_products_by_id_desc() -> ListProductsByIdDescStmt {
    ListProductsByIdDescStmt(
        "WITH filtered AS NOT MATERIALIZED ( SELECT id, user_id, name, description FROM products WHERE user_id = $1 AND strpos(lower(name), lower($2::text)) > 0 ) SELECT id, user_id, name, description FROM ( (SELECT * FROM filtered WHERE $3::boolean AND id < $4::uuid ORDER BY id DESC LIMIT $5::bigint) UNION ALL (SELECT * FROM filtered WHERE NOT $3::boolean ORDER BY id DESC LIMIT $5::bigint) ) page ORDER BY id DESC",
        None,
    )
}
impl ListProductsByIdDescStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub fn bind<'c, 'a, 's, C: GenericClient, T1: crate::StringSql>(
        &'s self,
        client: &'c C,
        user_id: &'a uuid::Uuid,
        filter_name: &'a T1,
        has_after: &'a bool,
        after_id: &'a uuid::Uuid,
        page_limit: &'a i64,
    ) -> ListProductsByIdDescQuery<'c, 'a, 's, C, ListProductsByIdDesc, 5> {
        ListProductsByIdDescQuery {
            client,
            params: [user_id, filter_name, has_after, after_id, page_limit],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<ListProductsByIdDescBorrowed, tokio_postgres::Error> {
                Ok(ListProductsByIdDescBorrowed {
                    id: row.try_get(0)?,
                    user_id: row.try_get(1)?,
                    name: row.try_get(2)?,
                    description: row.try_get(3)?,
                })
            },
            mapper: |it| ListProductsByIdDesc::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        ListProductsByIdDescParams<T1>,
        ListProductsByIdDescQuery<'c, 'a, 's, C, ListProductsByIdDesc, 5>,
        C,
    > for ListProductsByIdDescStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a ListProductsByIdDescParams<T1>,
    ) -> ListProductsByIdDescQuery<'c, 'a, 's, C, ListProductsByIdDesc, 5> {
        self.bind(
            client,
            &params.user_id,
            &params.filter_name,
            &params.has_after,
            &params.after_id,
            &params.page_limit,
        )
    }
}
pub struct ListProductsByNameAscStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn list_products_by_name_asc() -> ListProductsByNameAscStmt {
    ListProductsByNameAscStmt(
        "WITH filtered AS NOT MATERIALIZED ( SELECT id, user_id, name, description FROM products WHERE user_id = $1 AND strpos(lower(name), lower($2::text)) > 0 ) SELECT id, user_id, name, description FROM ( (SELECT * FROM filtered WHERE $3::boolean AND (name, id) > ($4::text, $5::uuid) ORDER BY name ASC, id ASC LIMIT $6::bigint) UNION ALL (SELECT * FROM filtered WHERE NOT $3::boolean ORDER BY name ASC, id ASC LIMIT $6::bigint) ) page ORDER BY name ASC, id ASC",
        None,
    )
}
impl ListProductsByNameAscStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub fn bind<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql>(
        &'s self,
        client: &'c C,
        user_id: &'a uuid::Uuid,
        filter_name: &'a T1,
        has_after: &'a bool,
        after_name: &'a T2,
        after_id: &'a uuid::Uuid,
        page_limit: &'a i64,
    ) -> ListProductsByNameAscQuery<'c, 'a, 's, C, ListProductsByNameAsc, 6> {
        ListProductsByNameAscQuery {
            client,
            params: [user_id, filter_name, has_after, after_name, after_id, page_limit],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<ListProductsByNameAscBorrowed, tokio_postgres::Error> {
                Ok(ListProductsByNameAscBorrowed {
                    id: row.try_get(0)?,
                    user_id: row.try_get(1)?,
                    name: row.try_get(2)?,
                    description: row.try_get(3)?,
                })
            },
            mapper: |it| ListProductsByNameAsc::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        ListProductsByNameAscParams<T1, T2>,
        ListProductsByNameAscQuery<'c, 'a, 's, C, ListProductsByNameAsc, 6>,
        C,
    > for ListProductsByNameAscStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a ListProductsByNameAscParams<T1, T2>,
    ) -> ListProductsByNameAscQuery<'c, 'a, 's, C, ListProductsByNameAsc, 6> {
        self.bind(
            client,
            &params.user_id,
            &params.filter_name,
            &params.has_after,
            &params.after_name,
            &params.after_id,
            &params.page_limit,
        )
    }
}
pub struct ListProductsByNameDescStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn list_products_by_name_desc() -> ListProductsByNameDescStmt {
    ListProductsByNameDescStmt(
        "WITH filtered AS NOT MATERIALIZED ( SELECT id, user_id, name, description FROM products WHERE user_id = $1 AND strpos(lower(name), lower($2::text)) > 0 ) SELECT id, user_id, name, description FROM ( (SELECT * FROM filtered WHERE $3::boolean AND (name, id) < ($4::text, $5::uuid) ORDER BY name DESC, id DESC LIMIT $6::bigint) UNION ALL (SELECT * FROM filtered WHERE NOT $3::boolean ORDER BY name DESC, id DESC LIMIT $6::bigint) ) page ORDER BY name DESC, id DESC",
        None,
    )
}
impl ListProductsByNameDescStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub fn bind<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql>(
        &'s self,
        client: &'c C,
        user_id: &'a uuid::Uuid,
        filter_name: &'a T1,
        has_after: &'a bool,
        after_name: &'a T2,
        after_id: &'a uuid::Uuid,
        page_limit: &'a i64,
    ) -> ListProductsByNameDescQuery<'c, 'a, 's, C, ListProductsByNameDesc, 6> {
        ListProductsByNameDescQuery {
            client,
            params: [user_id, filter_name, has_after, after_name, after_id, page_limit],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<ListProductsByNameDescBorrowed, tokio_postgres::Error> {
                Ok(ListProductsByNameDescBorrowed {
                    id: row.try_get(0)?,
                    user_id: row.try_get(1)?,
                    name: row.try_get(2)?,
                    description: row.try_get(3)?,
                })
            },
            mapper: |it| ListProductsByNameDesc::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        ListProductsByNameDescParams<T1, T2>,
        ListProductsByNameDescQuery<'c, 'a, 's, C, ListProductsByNameDesc, 6>,
        C,
    > for ListProductsByNameDescStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a ListProductsByNameDescParams<T1, T2>,
    ) -> ListProductsByNameDescQuery<'c, 'a, 's, C, ListProductsByNameDesc, 6> {
        self.bind(
            client,
            &params.user_id,
            &params.filter_name,
            &params.has_after,
            &params.after_name,
            &params.after_id,
            &params.page_limit,
        )
    }
}
