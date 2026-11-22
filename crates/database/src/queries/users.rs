// This file was generated with `cornucopia`. Do not modify.

#[derive(Debug)]
pub struct InsertUserParams<T1: crate::StringSql, T2: crate::StringSql> {
    pub first_name: T1,
    pub last_name: T2,
}
#[derive(Debug)]
pub struct ListUsersByIdAscParams<T1: crate::StringSql, T2: crate::StringSql> {
    pub has_after: bool,
    pub after_id: uuid::Uuid,
    pub scan_budget: i64,
    pub first_name_pattern: T1,
    pub last_name_pattern: T2,
    pub page_limit: i64,
}
#[derive(Debug)]
pub struct ListUsersByIdDescParams<T1: crate::StringSql, T2: crate::StringSql> {
    pub has_after: bool,
    pub after_id: uuid::Uuid,
    pub scan_budget: i64,
    pub first_name_pattern: T1,
    pub last_name_pattern: T2,
    pub page_limit: i64,
}
#[derive(Debug)]
pub struct ListUsersByFirstNameAscParams<
    T1: crate::StringSql,
    T2: crate::StringSql,
    T3: crate::StringSql,
> {
    pub has_after: bool,
    pub after_value: T1,
    pub after_id: uuid::Uuid,
    pub scan_budget: i64,
    pub first_name_pattern: T2,
    pub last_name_pattern: T3,
    pub page_limit: i64,
}
#[derive(Debug)]
pub struct ListUsersByFirstNameDescParams<
    T1: crate::StringSql,
    T2: crate::StringSql,
    T3: crate::StringSql,
> {
    pub has_after: bool,
    pub after_value: T1,
    pub after_id: uuid::Uuid,
    pub scan_budget: i64,
    pub first_name_pattern: T2,
    pub last_name_pattern: T3,
    pub page_limit: i64,
}
#[derive(Debug)]
pub struct ListUsersByLastNameAscParams<
    T1: crate::StringSql,
    T2: crate::StringSql,
    T3: crate::StringSql,
> {
    pub has_after: bool,
    pub after_value: T1,
    pub after_id: uuid::Uuid,
    pub scan_budget: i64,
    pub first_name_pattern: T2,
    pub last_name_pattern: T3,
    pub page_limit: i64,
}
#[derive(Debug)]
pub struct ListUsersByLastNameDescParams<
    T1: crate::StringSql,
    T2: crate::StringSql,
    T3: crate::StringSql,
> {
    pub has_after: bool,
    pub after_value: T1,
    pub after_id: uuid::Uuid,
    pub scan_budget: i64,
    pub first_name_pattern: T2,
    pub last_name_pattern: T3,
    pub page_limit: i64,
}
#[derive(Debug)]
pub struct GetUserByIdentityParams<T1: crate::StringSql, T2: crate::StringSql> {
    pub issuer: T1,
    pub subject: T2,
}
#[derive(Debug)]
pub struct ProvisionUserByIdentityParams<
    T1: crate::StringSql,
    T2: crate::StringSql,
    T3: crate::StringSql,
    T4: crate::StringSql,
> {
    pub name: T1,
    pub email: T2,
    pub issuer: T3,
    pub subject: T4,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ListUsersByIdAsc {
    pub id: uuid::Uuid,
    pub first_name: String,
    pub last_name: String,
}
pub struct ListUsersByIdAscBorrowed<'a> {
    pub id: uuid::Uuid,
    pub first_name: &'a str,
    pub last_name: &'a str,
}
impl<'a> From<ListUsersByIdAscBorrowed<'a>> for ListUsersByIdAsc {
    fn from(
        ListUsersByIdAscBorrowed {
            id,
            first_name,
            last_name,
        }: ListUsersByIdAscBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            first_name: first_name.into(),
            last_name: last_name.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct ListUsersByIdDesc {
    pub id: uuid::Uuid,
    pub first_name: String,
    pub last_name: String,
}
pub struct ListUsersByIdDescBorrowed<'a> {
    pub id: uuid::Uuid,
    pub first_name: &'a str,
    pub last_name: &'a str,
}
impl<'a> From<ListUsersByIdDescBorrowed<'a>> for ListUsersByIdDesc {
    fn from(
        ListUsersByIdDescBorrowed {
            id,
            first_name,
            last_name,
        }: ListUsersByIdDescBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            first_name: first_name.into(),
            last_name: last_name.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct ListUsersByFirstNameAsc {
    pub id: uuid::Uuid,
    pub first_name: String,
    pub last_name: String,
}
pub struct ListUsersByFirstNameAscBorrowed<'a> {
    pub id: uuid::Uuid,
    pub first_name: &'a str,
    pub last_name: &'a str,
}
impl<'a> From<ListUsersByFirstNameAscBorrowed<'a>> for ListUsersByFirstNameAsc {
    fn from(
        ListUsersByFirstNameAscBorrowed {
            id,
            first_name,
            last_name,
        }: ListUsersByFirstNameAscBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            first_name: first_name.into(),
            last_name: last_name.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct ListUsersByFirstNameDesc {
    pub id: uuid::Uuid,
    pub first_name: String,
    pub last_name: String,
}
pub struct ListUsersByFirstNameDescBorrowed<'a> {
    pub id: uuid::Uuid,
    pub first_name: &'a str,
    pub last_name: &'a str,
}
impl<'a> From<ListUsersByFirstNameDescBorrowed<'a>> for ListUsersByFirstNameDesc {
    fn from(
        ListUsersByFirstNameDescBorrowed {
            id,
            first_name,
            last_name,
        }: ListUsersByFirstNameDescBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            first_name: first_name.into(),
            last_name: last_name.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct ListUsersByLastNameAsc {
    pub id: uuid::Uuid,
    pub first_name: String,
    pub last_name: String,
}
pub struct ListUsersByLastNameAscBorrowed<'a> {
    pub id: uuid::Uuid,
    pub first_name: &'a str,
    pub last_name: &'a str,
}
impl<'a> From<ListUsersByLastNameAscBorrowed<'a>> for ListUsersByLastNameAsc {
    fn from(
        ListUsersByLastNameAscBorrowed {
            id,
            first_name,
            last_name,
        }: ListUsersByLastNameAscBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            first_name: first_name.into(),
            last_name: last_name.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct ListUsersByLastNameDesc {
    pub id: uuid::Uuid,
    pub first_name: String,
    pub last_name: String,
}
pub struct ListUsersByLastNameDescBorrowed<'a> {
    pub id: uuid::Uuid,
    pub first_name: &'a str,
    pub last_name: &'a str,
}
impl<'a> From<ListUsersByLastNameDescBorrowed<'a>> for ListUsersByLastNameDesc {
    fn from(
        ListUsersByLastNameDescBorrowed {
            id,
            first_name,
            last_name,
        }: ListUsersByLastNameDescBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            first_name: first_name.into(),
            last_name: last_name.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct GetUserById {
    pub id: uuid::Uuid,
    pub first_name: String,
    pub last_name: String,
}
pub struct GetUserByIdBorrowed<'a> {
    pub id: uuid::Uuid,
    pub first_name: &'a str,
    pub last_name: &'a str,
}
impl<'a> From<GetUserByIdBorrowed<'a>> for GetUserById {
    fn from(
        GetUserByIdBorrowed {
            id,
            first_name,
            last_name,
        }: GetUserByIdBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            first_name: first_name.into(),
            last_name: last_name.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct GetUserByIdentity {
    pub id: uuid::Uuid,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
}
pub struct GetUserByIdentityBorrowed<'a> {
    pub id: uuid::Uuid,
    pub email: &'a str,
    pub first_name: &'a str,
    pub last_name: &'a str,
}
impl<'a> From<GetUserByIdentityBorrowed<'a>> for GetUserByIdentity {
    fn from(
        GetUserByIdentityBorrowed {
            id,
            email,
            first_name,
            last_name,
        }: GetUserByIdentityBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            email: email.into(),
            first_name: first_name.into(),
            last_name: last_name.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct ProvisionUserByIdentity {
    pub id: uuid::Uuid,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub inserted: bool,
}
pub struct ProvisionUserByIdentityBorrowed<'a> {
    pub id: uuid::Uuid,
    pub email: &'a str,
    pub first_name: &'a str,
    pub last_name: &'a str,
    pub inserted: bool,
}
impl<'a> From<ProvisionUserByIdentityBorrowed<'a>> for ProvisionUserByIdentity {
    fn from(
        ProvisionUserByIdentityBorrowed {
            id,
            email,
            first_name,
            last_name,
            inserted,
        }: ProvisionUserByIdentityBorrowed<'a>,
    ) -> Self {
        Self {
            id,
            email: email.into(),
            first_name: first_name.into(),
            last_name: last_name.into(),
            inserted,
        }
    }
}
use crate::client::async_::GenericClient;
use futures::{self, StreamExt, TryStreamExt};
pub struct ListUsersByIdAscQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor: fn(&tokio_postgres::Row) -> Result<ListUsersByIdAscBorrowed, tokio_postgres::Error>,
    mapper: fn(ListUsersByIdAscBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> ListUsersByIdAscQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(ListUsersByIdAscBorrowed) -> R,
    ) -> ListUsersByIdAscQuery<'c, 'a, 's, C, R, N> {
        ListUsersByIdAscQuery {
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
pub struct ListUsersByIdDescQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor: fn(&tokio_postgres::Row) -> Result<ListUsersByIdDescBorrowed, tokio_postgres::Error>,
    mapper: fn(ListUsersByIdDescBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> ListUsersByIdDescQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(ListUsersByIdDescBorrowed) -> R,
    ) -> ListUsersByIdDescQuery<'c, 'a, 's, C, R, N> {
        ListUsersByIdDescQuery {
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
pub struct ListUsersByFirstNameAscQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor:
        fn(&tokio_postgres::Row) -> Result<ListUsersByFirstNameAscBorrowed, tokio_postgres::Error>,
    mapper: fn(ListUsersByFirstNameAscBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> ListUsersByFirstNameAscQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(ListUsersByFirstNameAscBorrowed) -> R,
    ) -> ListUsersByFirstNameAscQuery<'c, 'a, 's, C, R, N> {
        ListUsersByFirstNameAscQuery {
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
pub struct ListUsersByFirstNameDescQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor:
        fn(&tokio_postgres::Row) -> Result<ListUsersByFirstNameDescBorrowed, tokio_postgres::Error>,
    mapper: fn(ListUsersByFirstNameDescBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> ListUsersByFirstNameDescQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(ListUsersByFirstNameDescBorrowed) -> R,
    ) -> ListUsersByFirstNameDescQuery<'c, 'a, 's, C, R, N> {
        ListUsersByFirstNameDescQuery {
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
pub struct ListUsersByLastNameAscQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor:
        fn(&tokio_postgres::Row) -> Result<ListUsersByLastNameAscBorrowed, tokio_postgres::Error>,
    mapper: fn(ListUsersByLastNameAscBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> ListUsersByLastNameAscQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(ListUsersByLastNameAscBorrowed) -> R,
    ) -> ListUsersByLastNameAscQuery<'c, 'a, 's, C, R, N> {
        ListUsersByLastNameAscQuery {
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
pub struct ListUsersByLastNameDescQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor:
        fn(&tokio_postgres::Row) -> Result<ListUsersByLastNameDescBorrowed, tokio_postgres::Error>,
    mapper: fn(ListUsersByLastNameDescBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> ListUsersByLastNameDescQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(ListUsersByLastNameDescBorrowed) -> R,
    ) -> ListUsersByLastNameDescQuery<'c, 'a, 's, C, R, N> {
        ListUsersByLastNameDescQuery {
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
pub struct GetUserByIdQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor: fn(&tokio_postgres::Row) -> Result<GetUserByIdBorrowed, tokio_postgres::Error>,
    mapper: fn(GetUserByIdBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> GetUserByIdQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(GetUserByIdBorrowed) -> R,
    ) -> GetUserByIdQuery<'c, 'a, 's, C, R, N> {
        GetUserByIdQuery {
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
pub struct GetUserByIdentityQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor: fn(&tokio_postgres::Row) -> Result<GetUserByIdentityBorrowed, tokio_postgres::Error>,
    mapper: fn(GetUserByIdentityBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> GetUserByIdentityQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(GetUserByIdentityBorrowed) -> R,
    ) -> GetUserByIdentityQuery<'c, 'a, 's, C, R, N> {
        GetUserByIdentityQuery {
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
pub struct ProvisionUserByIdentityQuery<'c, 'a, 's, C: GenericClient, T, const N: usize> {
    client: &'c C,
    params: [&'a (dyn postgres_types::ToSql + Sync); N],
    query: &'static str,
    cached: Option<&'s tokio_postgres::Statement>,
    extractor:
        fn(&tokio_postgres::Row) -> Result<ProvisionUserByIdentityBorrowed, tokio_postgres::Error>,
    mapper: fn(ProvisionUserByIdentityBorrowed) -> T,
}
impl<'c, 'a, 's, C, T: 'c, const N: usize> ProvisionUserByIdentityQuery<'c, 'a, 's, C, T, N>
where
    C: GenericClient,
{
    pub fn map<R>(
        self,
        mapper: fn(ProvisionUserByIdentityBorrowed) -> R,
    ) -> ProvisionUserByIdentityQuery<'c, 'a, 's, C, R, N> {
        ProvisionUserByIdentityQuery {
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
pub struct InsertUserStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn insert_user() -> InsertUserStmt {
    InsertUserStmt(
        "INSERT INTO users (first_name, last_name) VALUES ($1, $2)",
        None,
    )
}
impl InsertUserStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub async fn bind<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql>(
        &'s self,
        client: &'c C,
        first_name: &'a T1,
        last_name: &'a T2,
    ) -> Result<u64, tokio_postgres::Error> {
        client.execute(self.0, &[first_name, last_name]).await
    }
}
impl<'a, C: GenericClient + Send + Sync, T1: crate::StringSql, T2: crate::StringSql>
    crate::client::async_::Params<
        'a,
        'a,
        'a,
        InsertUserParams<T1, T2>,
        std::pin::Pin<
            Box<dyn futures::Future<Output = Result<u64, tokio_postgres::Error>> + Send + 'a>,
        >,
        C,
    > for InsertUserStmt
{
    fn params(
        &'a self,
        client: &'a C,
        params: &'a InsertUserParams<T1, T2>,
    ) -> std::pin::Pin<
        Box<dyn futures::Future<Output = Result<u64, tokio_postgres::Error>> + Send + 'a>,
    > {
        Box::pin(self.bind(client, &params.first_name, &params.last_name))
    }
}
pub struct ListUsersByIdAscStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn list_users_by_id_asc() -> ListUsersByIdAscStmt {
    ListUsersByIdAscStmt(
        "WITH scanned AS NOT MATERIALIZED ( SELECT * FROM ( (SELECT id, first_name, last_name FROM users WHERE $1::boolean AND id > $2::uuid ORDER BY id ASC LIMIT $3::bigint) UNION ALL (SELECT id, first_name, last_name FROM users WHERE NOT $1::boolean ORDER BY id ASC LIMIT $3::bigint) ) s ), fast AS MATERIALIZED ( SELECT * FROM scanned WHERE first_name ILIKE $4::text AND last_name ILIKE $5::text ORDER BY id ASC LIMIT $6::bigint ), decision AS MATERIALIZED ( SELECT (SELECT count(*) FROM fast) < $6::bigint AND (SELECT count(*) FROM scanned) = $3::bigint AS fallback ), matches AS MATERIALIZED ( SELECT id, first_name, last_name FROM users WHERE (first_name || ' ' || last_name) ILIKE $4::text AND (first_name || ' ' || last_name) ILIKE $5::text AND first_name ILIKE $4::text AND last_name ILIKE $5::text ) SELECT id, first_name, last_name FROM ( (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision)) UNION ALL (SELECT * FROM matches WHERE (SELECT fallback FROM decision) AND (NOT $1::boolean OR id > $2::uuid) ORDER BY id ASC LIMIT $6::bigint) ) page ORDER BY id ASC",
        None,
    )
}
impl ListUsersByIdAscStmt {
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
        has_after: &'a bool,
        after_id: &'a uuid::Uuid,
        scan_budget: &'a i64,
        first_name_pattern: &'a T1,
        last_name_pattern: &'a T2,
        page_limit: &'a i64,
    ) -> ListUsersByIdAscQuery<'c, 'a, 's, C, ListUsersByIdAsc, 6> {
        ListUsersByIdAscQuery {
            client,
            params: [
                has_after,
                after_id,
                scan_budget,
                first_name_pattern,
                last_name_pattern,
                page_limit,
            ],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<ListUsersByIdAscBorrowed, tokio_postgres::Error> {
                Ok(ListUsersByIdAscBorrowed {
                    id: row.try_get(0)?,
                    first_name: row.try_get(1)?,
                    last_name: row.try_get(2)?,
                })
            },
            mapper: |it| ListUsersByIdAsc::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        ListUsersByIdAscParams<T1, T2>,
        ListUsersByIdAscQuery<'c, 'a, 's, C, ListUsersByIdAsc, 6>,
        C,
    > for ListUsersByIdAscStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a ListUsersByIdAscParams<T1, T2>,
    ) -> ListUsersByIdAscQuery<'c, 'a, 's, C, ListUsersByIdAsc, 6> {
        self.bind(
            client,
            &params.has_after,
            &params.after_id,
            &params.scan_budget,
            &params.first_name_pattern,
            &params.last_name_pattern,
            &params.page_limit,
        )
    }
}
pub struct ListUsersByIdDescStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn list_users_by_id_desc() -> ListUsersByIdDescStmt {
    ListUsersByIdDescStmt(
        "WITH scanned AS NOT MATERIALIZED ( SELECT * FROM ( (SELECT id, first_name, last_name FROM users WHERE $1::boolean AND id < $2::uuid ORDER BY id DESC LIMIT $3::bigint) UNION ALL (SELECT id, first_name, last_name FROM users WHERE NOT $1::boolean ORDER BY id DESC LIMIT $3::bigint) ) s ), fast AS MATERIALIZED ( SELECT * FROM scanned WHERE first_name ILIKE $4::text AND last_name ILIKE $5::text ORDER BY id DESC LIMIT $6::bigint ), decision AS MATERIALIZED ( SELECT (SELECT count(*) FROM fast) < $6::bigint AND (SELECT count(*) FROM scanned) = $3::bigint AS fallback ), matches AS MATERIALIZED ( SELECT id, first_name, last_name FROM users WHERE (first_name || ' ' || last_name) ILIKE $4::text AND (first_name || ' ' || last_name) ILIKE $5::text AND first_name ILIKE $4::text AND last_name ILIKE $5::text ) SELECT id, first_name, last_name FROM ( (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision)) UNION ALL (SELECT * FROM matches WHERE (SELECT fallback FROM decision) AND (NOT $1::boolean OR id < $2::uuid) ORDER BY id DESC LIMIT $6::bigint) ) page ORDER BY id DESC",
        None,
    )
}
impl ListUsersByIdDescStmt {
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
        has_after: &'a bool,
        after_id: &'a uuid::Uuid,
        scan_budget: &'a i64,
        first_name_pattern: &'a T1,
        last_name_pattern: &'a T2,
        page_limit: &'a i64,
    ) -> ListUsersByIdDescQuery<'c, 'a, 's, C, ListUsersByIdDesc, 6> {
        ListUsersByIdDescQuery {
            client,
            params: [
                has_after,
                after_id,
                scan_budget,
                first_name_pattern,
                last_name_pattern,
                page_limit,
            ],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<ListUsersByIdDescBorrowed, tokio_postgres::Error> {
                Ok(ListUsersByIdDescBorrowed {
                    id: row.try_get(0)?,
                    first_name: row.try_get(1)?,
                    last_name: row.try_get(2)?,
                })
            },
            mapper: |it| ListUsersByIdDesc::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        ListUsersByIdDescParams<T1, T2>,
        ListUsersByIdDescQuery<'c, 'a, 's, C, ListUsersByIdDesc, 6>,
        C,
    > for ListUsersByIdDescStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a ListUsersByIdDescParams<T1, T2>,
    ) -> ListUsersByIdDescQuery<'c, 'a, 's, C, ListUsersByIdDesc, 6> {
        self.bind(
            client,
            &params.has_after,
            &params.after_id,
            &params.scan_budget,
            &params.first_name_pattern,
            &params.last_name_pattern,
            &params.page_limit,
        )
    }
}
pub struct ListUsersByFirstNameAscStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn list_users_by_first_name_asc() -> ListUsersByFirstNameAscStmt {
    ListUsersByFirstNameAscStmt(
        "WITH scanned AS NOT MATERIALIZED ( SELECT * FROM ( (SELECT id, first_name, last_name FROM users WHERE $1::boolean AND (first_name, id) > ($2::text, $3::uuid) ORDER BY first_name ASC, id ASC LIMIT $4::bigint) UNION ALL (SELECT id, first_name, last_name FROM users WHERE NOT $1::boolean ORDER BY first_name ASC, id ASC LIMIT $4::bigint) ) s ), fast AS MATERIALIZED ( SELECT * FROM scanned WHERE first_name ILIKE $5::text AND last_name ILIKE $6::text ORDER BY first_name ASC, id ASC LIMIT $7::bigint ), decision AS MATERIALIZED ( SELECT (SELECT count(*) FROM fast) < $7::bigint AND (SELECT count(*) FROM scanned) = $4::bigint AS fallback ), matches AS MATERIALIZED ( SELECT id, first_name, last_name FROM users WHERE (first_name || ' ' || last_name) ILIKE $5::text AND (first_name || ' ' || last_name) ILIKE $6::text AND first_name ILIKE $5::text AND last_name ILIKE $6::text ) SELECT id, first_name, last_name FROM ( (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision)) UNION ALL (SELECT * FROM matches WHERE (SELECT fallback FROM decision) AND (NOT $1::boolean OR (first_name, id) > ($2::text, $3::uuid)) ORDER BY first_name ASC, id ASC LIMIT $7::bigint) ) page ORDER BY first_name ASC, id ASC",
        None,
    )
}
impl ListUsersByFirstNameAscStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub fn bind<
        'c,
        'a,
        's,
        C: GenericClient,
        T1: crate::StringSql,
        T2: crate::StringSql,
        T3: crate::StringSql,
    >(
        &'s self,
        client: &'c C,
        has_after: &'a bool,
        after_value: &'a T1,
        after_id: &'a uuid::Uuid,
        scan_budget: &'a i64,
        first_name_pattern: &'a T2,
        last_name_pattern: &'a T3,
        page_limit: &'a i64,
    ) -> ListUsersByFirstNameAscQuery<'c, 'a, 's, C, ListUsersByFirstNameAsc, 7> {
        ListUsersByFirstNameAscQuery {
            client,
            params: [
                has_after,
                after_value,
                after_id,
                scan_budget,
                first_name_pattern,
                last_name_pattern,
                page_limit,
            ],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<ListUsersByFirstNameAscBorrowed, tokio_postgres::Error> {
                Ok(ListUsersByFirstNameAscBorrowed {
                    id: row.try_get(0)?,
                    first_name: row.try_get(1)?,
                    last_name: row.try_get(2)?,
                })
            },
            mapper: |it| ListUsersByFirstNameAsc::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql, T3: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        ListUsersByFirstNameAscParams<T1, T2, T3>,
        ListUsersByFirstNameAscQuery<'c, 'a, 's, C, ListUsersByFirstNameAsc, 7>,
        C,
    > for ListUsersByFirstNameAscStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a ListUsersByFirstNameAscParams<T1, T2, T3>,
    ) -> ListUsersByFirstNameAscQuery<'c, 'a, 's, C, ListUsersByFirstNameAsc, 7> {
        self.bind(
            client,
            &params.has_after,
            &params.after_value,
            &params.after_id,
            &params.scan_budget,
            &params.first_name_pattern,
            &params.last_name_pattern,
            &params.page_limit,
        )
    }
}
pub struct ListUsersByFirstNameDescStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn list_users_by_first_name_desc() -> ListUsersByFirstNameDescStmt {
    ListUsersByFirstNameDescStmt(
        "WITH scanned AS NOT MATERIALIZED ( SELECT * FROM ( (SELECT id, first_name, last_name FROM users WHERE $1::boolean AND (first_name, id) < ($2::text, $3::uuid) ORDER BY first_name DESC, id DESC LIMIT $4::bigint) UNION ALL (SELECT id, first_name, last_name FROM users WHERE NOT $1::boolean ORDER BY first_name DESC, id DESC LIMIT $4::bigint) ) s ), fast AS MATERIALIZED ( SELECT * FROM scanned WHERE first_name ILIKE $5::text AND last_name ILIKE $6::text ORDER BY first_name DESC, id DESC LIMIT $7::bigint ), decision AS MATERIALIZED ( SELECT (SELECT count(*) FROM fast) < $7::bigint AND (SELECT count(*) FROM scanned) = $4::bigint AS fallback ), matches AS MATERIALIZED ( SELECT id, first_name, last_name FROM users WHERE (first_name || ' ' || last_name) ILIKE $5::text AND (first_name || ' ' || last_name) ILIKE $6::text AND first_name ILIKE $5::text AND last_name ILIKE $6::text ) SELECT id, first_name, last_name FROM ( (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision)) UNION ALL (SELECT * FROM matches WHERE (SELECT fallback FROM decision) AND (NOT $1::boolean OR (first_name, id) < ($2::text, $3::uuid)) ORDER BY first_name DESC, id DESC LIMIT $7::bigint) ) page ORDER BY first_name DESC, id DESC",
        None,
    )
}
impl ListUsersByFirstNameDescStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub fn bind<
        'c,
        'a,
        's,
        C: GenericClient,
        T1: crate::StringSql,
        T2: crate::StringSql,
        T3: crate::StringSql,
    >(
        &'s self,
        client: &'c C,
        has_after: &'a bool,
        after_value: &'a T1,
        after_id: &'a uuid::Uuid,
        scan_budget: &'a i64,
        first_name_pattern: &'a T2,
        last_name_pattern: &'a T3,
        page_limit: &'a i64,
    ) -> ListUsersByFirstNameDescQuery<'c, 'a, 's, C, ListUsersByFirstNameDesc, 7> {
        ListUsersByFirstNameDescQuery {
            client,
            params: [
                has_after,
                after_value,
                after_id,
                scan_budget,
                first_name_pattern,
                last_name_pattern,
                page_limit,
            ],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<ListUsersByFirstNameDescBorrowed, tokio_postgres::Error> {
                Ok(ListUsersByFirstNameDescBorrowed {
                    id: row.try_get(0)?,
                    first_name: row.try_get(1)?,
                    last_name: row.try_get(2)?,
                })
            },
            mapper: |it| ListUsersByFirstNameDesc::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql, T3: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        ListUsersByFirstNameDescParams<T1, T2, T3>,
        ListUsersByFirstNameDescQuery<'c, 'a, 's, C, ListUsersByFirstNameDesc, 7>,
        C,
    > for ListUsersByFirstNameDescStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a ListUsersByFirstNameDescParams<T1, T2, T3>,
    ) -> ListUsersByFirstNameDescQuery<'c, 'a, 's, C, ListUsersByFirstNameDesc, 7> {
        self.bind(
            client,
            &params.has_after,
            &params.after_value,
            &params.after_id,
            &params.scan_budget,
            &params.first_name_pattern,
            &params.last_name_pattern,
            &params.page_limit,
        )
    }
}
pub struct ListUsersByLastNameAscStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn list_users_by_last_name_asc() -> ListUsersByLastNameAscStmt {
    ListUsersByLastNameAscStmt(
        "WITH scanned AS NOT MATERIALIZED ( SELECT * FROM ( (SELECT id, first_name, last_name FROM users WHERE $1::boolean AND (last_name, id) > ($2::text, $3::uuid) ORDER BY last_name ASC, id ASC LIMIT $4::bigint) UNION ALL (SELECT id, first_name, last_name FROM users WHERE NOT $1::boolean ORDER BY last_name ASC, id ASC LIMIT $4::bigint) ) s ), fast AS MATERIALIZED ( SELECT * FROM scanned WHERE first_name ILIKE $5::text AND last_name ILIKE $6::text ORDER BY last_name ASC, id ASC LIMIT $7::bigint ), decision AS MATERIALIZED ( SELECT (SELECT count(*) FROM fast) < $7::bigint AND (SELECT count(*) FROM scanned) = $4::bigint AS fallback ), matches AS MATERIALIZED ( SELECT id, first_name, last_name FROM users WHERE (first_name || ' ' || last_name) ILIKE $5::text AND (first_name || ' ' || last_name) ILIKE $6::text AND first_name ILIKE $5::text AND last_name ILIKE $6::text ) SELECT id, first_name, last_name FROM ( (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision)) UNION ALL (SELECT * FROM matches WHERE (SELECT fallback FROM decision) AND (NOT $1::boolean OR (last_name, id) > ($2::text, $3::uuid)) ORDER BY last_name ASC, id ASC LIMIT $7::bigint) ) page ORDER BY last_name ASC, id ASC",
        None,
    )
}
impl ListUsersByLastNameAscStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub fn bind<
        'c,
        'a,
        's,
        C: GenericClient,
        T1: crate::StringSql,
        T2: crate::StringSql,
        T3: crate::StringSql,
    >(
        &'s self,
        client: &'c C,
        has_after: &'a bool,
        after_value: &'a T1,
        after_id: &'a uuid::Uuid,
        scan_budget: &'a i64,
        first_name_pattern: &'a T2,
        last_name_pattern: &'a T3,
        page_limit: &'a i64,
    ) -> ListUsersByLastNameAscQuery<'c, 'a, 's, C, ListUsersByLastNameAsc, 7> {
        ListUsersByLastNameAscQuery {
            client,
            params: [
                has_after,
                after_value,
                after_id,
                scan_budget,
                first_name_pattern,
                last_name_pattern,
                page_limit,
            ],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<ListUsersByLastNameAscBorrowed, tokio_postgres::Error> {
                Ok(ListUsersByLastNameAscBorrowed {
                    id: row.try_get(0)?,
                    first_name: row.try_get(1)?,
                    last_name: row.try_get(2)?,
                })
            },
            mapper: |it| ListUsersByLastNameAsc::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql, T3: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        ListUsersByLastNameAscParams<T1, T2, T3>,
        ListUsersByLastNameAscQuery<'c, 'a, 's, C, ListUsersByLastNameAsc, 7>,
        C,
    > for ListUsersByLastNameAscStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a ListUsersByLastNameAscParams<T1, T2, T3>,
    ) -> ListUsersByLastNameAscQuery<'c, 'a, 's, C, ListUsersByLastNameAsc, 7> {
        self.bind(
            client,
            &params.has_after,
            &params.after_value,
            &params.after_id,
            &params.scan_budget,
            &params.first_name_pattern,
            &params.last_name_pattern,
            &params.page_limit,
        )
    }
}
pub struct ListUsersByLastNameDescStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn list_users_by_last_name_desc() -> ListUsersByLastNameDescStmt {
    ListUsersByLastNameDescStmt(
        "WITH scanned AS NOT MATERIALIZED ( SELECT * FROM ( (SELECT id, first_name, last_name FROM users WHERE $1::boolean AND (last_name, id) < ($2::text, $3::uuid) ORDER BY last_name DESC, id DESC LIMIT $4::bigint) UNION ALL (SELECT id, first_name, last_name FROM users WHERE NOT $1::boolean ORDER BY last_name DESC, id DESC LIMIT $4::bigint) ) s ), fast AS MATERIALIZED ( SELECT * FROM scanned WHERE first_name ILIKE $5::text AND last_name ILIKE $6::text ORDER BY last_name DESC, id DESC LIMIT $7::bigint ), decision AS MATERIALIZED ( SELECT (SELECT count(*) FROM fast) < $7::bigint AND (SELECT count(*) FROM scanned) = $4::bigint AS fallback ), matches AS MATERIALIZED ( SELECT id, first_name, last_name FROM users WHERE (first_name || ' ' || last_name) ILIKE $5::text AND (first_name || ' ' || last_name) ILIKE $6::text AND first_name ILIKE $5::text AND last_name ILIKE $6::text ) SELECT id, first_name, last_name FROM ( (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision)) UNION ALL (SELECT * FROM matches WHERE (SELECT fallback FROM decision) AND (NOT $1::boolean OR (last_name, id) < ($2::text, $3::uuid)) ORDER BY last_name DESC, id DESC LIMIT $7::bigint) ) page ORDER BY last_name DESC, id DESC",
        None,
    )
}
impl ListUsersByLastNameDescStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub fn bind<
        'c,
        'a,
        's,
        C: GenericClient,
        T1: crate::StringSql,
        T2: crate::StringSql,
        T3: crate::StringSql,
    >(
        &'s self,
        client: &'c C,
        has_after: &'a bool,
        after_value: &'a T1,
        after_id: &'a uuid::Uuid,
        scan_budget: &'a i64,
        first_name_pattern: &'a T2,
        last_name_pattern: &'a T3,
        page_limit: &'a i64,
    ) -> ListUsersByLastNameDescQuery<'c, 'a, 's, C, ListUsersByLastNameDesc, 7> {
        ListUsersByLastNameDescQuery {
            client,
            params: [
                has_after,
                after_value,
                after_id,
                scan_budget,
                first_name_pattern,
                last_name_pattern,
                page_limit,
            ],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<ListUsersByLastNameDescBorrowed, tokio_postgres::Error> {
                Ok(ListUsersByLastNameDescBorrowed {
                    id: row.try_get(0)?,
                    first_name: row.try_get(1)?,
                    last_name: row.try_get(2)?,
                })
            },
            mapper: |it| ListUsersByLastNameDesc::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql, T3: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        ListUsersByLastNameDescParams<T1, T2, T3>,
        ListUsersByLastNameDescQuery<'c, 'a, 's, C, ListUsersByLastNameDesc, 7>,
        C,
    > for ListUsersByLastNameDescStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a ListUsersByLastNameDescParams<T1, T2, T3>,
    ) -> ListUsersByLastNameDescQuery<'c, 'a, 's, C, ListUsersByLastNameDesc, 7> {
        self.bind(
            client,
            &params.has_after,
            &params.after_value,
            &params.after_id,
            &params.scan_budget,
            &params.first_name_pattern,
            &params.last_name_pattern,
            &params.page_limit,
        )
    }
}
pub struct GetUserByIdStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn get_user_by_id() -> GetUserByIdStmt {
    GetUserByIdStmt(
        "SELECT id, first_name, last_name FROM users WHERE id = $1",
        None,
    )
}
impl GetUserByIdStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub fn bind<'c, 'a, 's, C: GenericClient>(
        &'s self,
        client: &'c C,
        id: &'a uuid::Uuid,
    ) -> GetUserByIdQuery<'c, 'a, 's, C, GetUserById, 1> {
        GetUserByIdQuery {
            client,
            params: [id],
            query: self.0,
            cached: self.1.as_ref(),
            extractor:
                |row: &tokio_postgres::Row| -> Result<GetUserByIdBorrowed, tokio_postgres::Error> {
                    Ok(GetUserByIdBorrowed {
                        id: row.try_get(0)?,
                        first_name: row.try_get(1)?,
                        last_name: row.try_get(2)?,
                    })
                },
            mapper: |it| GetUserById::from(it),
        }
    }
}
pub struct DeleteUserByIdStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn delete_user_by_id() -> DeleteUserByIdStmt {
    DeleteUserByIdStmt("DELETE FROM users WHERE id = $1", None)
}
impl DeleteUserByIdStmt {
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
    ) -> Result<u64, tokio_postgres::Error> {
        client.execute(self.0, &[id]).await
    }
}
pub struct GetUserByIdentityStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn get_user_by_identity() -> GetUserByIdentityStmt {
    GetUserByIdentityStmt(
        "SELECT id, email, first_name, last_name FROM users WHERE auth_issuer = $1 AND auth_subject = $2 AND email IS NOT NULL",
        None,
    )
}
impl GetUserByIdentityStmt {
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
        issuer: &'a T1,
        subject: &'a T2,
    ) -> GetUserByIdentityQuery<'c, 'a, 's, C, GetUserByIdentity, 2> {
        GetUserByIdentityQuery {
            client,
            params: [issuer, subject],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<GetUserByIdentityBorrowed, tokio_postgres::Error> {
                Ok(GetUserByIdentityBorrowed {
                    id: row.try_get(0)?,
                    email: row.try_get(1)?,
                    first_name: row.try_get(2)?,
                    last_name: row.try_get(3)?,
                })
            },
            mapper: |it| GetUserByIdentity::from(it),
        }
    }
}
impl<'c, 'a, 's, C: GenericClient, T1: crate::StringSql, T2: crate::StringSql>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        GetUserByIdentityParams<T1, T2>,
        GetUserByIdentityQuery<'c, 'a, 's, C, GetUserByIdentity, 2>,
        C,
    > for GetUserByIdentityStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a GetUserByIdentityParams<T1, T2>,
    ) -> GetUserByIdentityQuery<'c, 'a, 's, C, GetUserByIdentity, 2> {
        self.bind(client, &params.issuer, &params.subject)
    }
}
pub struct ProvisionUserByIdentityStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn provision_user_by_identity() -> ProvisionUserByIdentityStmt {
    ProvisionUserByIdentityStmt(
        "INSERT INTO users (first_name, last_name, email, auth_issuer, auth_subject) VALUES ($1, '', $2, $3, $4) ON CONFLICT (auth_issuer, auth_subject) DO UPDATE SET auth_subject = EXCLUDED.auth_subject RETURNING id, email, first_name, last_name, (xmax = 0) AS inserted",
        None,
    )
}
impl ProvisionUserByIdentityStmt {
    pub async fn prepare<'a, C: GenericClient>(
        mut self,
        client: &'a C,
    ) -> Result<Self, tokio_postgres::Error> {
        self.1 = Some(client.prepare(self.0).await?);
        Ok(self)
    }
    pub fn bind<
        'c,
        'a,
        's,
        C: GenericClient,
        T1: crate::StringSql,
        T2: crate::StringSql,
        T3: crate::StringSql,
        T4: crate::StringSql,
    >(
        &'s self,
        client: &'c C,
        name: &'a T1,
        email: &'a T2,
        issuer: &'a T3,
        subject: &'a T4,
    ) -> ProvisionUserByIdentityQuery<'c, 'a, 's, C, ProvisionUserByIdentity, 4> {
        ProvisionUserByIdentityQuery {
            client,
            params: [name, email, issuer, subject],
            query: self.0,
            cached: self.1.as_ref(),
            extractor: |
                row: &tokio_postgres::Row,
            | -> Result<ProvisionUserByIdentityBorrowed, tokio_postgres::Error> {
                Ok(ProvisionUserByIdentityBorrowed {
                    id: row.try_get(0)?,
                    email: row.try_get(1)?,
                    first_name: row.try_get(2)?,
                    last_name: row.try_get(3)?,
                    inserted: row.try_get(4)?,
                })
            },
            mapper: |it| ProvisionUserByIdentity::from(it),
        }
    }
}
impl<
    'c,
    'a,
    's,
    C: GenericClient,
    T1: crate::StringSql,
    T2: crate::StringSql,
    T3: crate::StringSql,
    T4: crate::StringSql,
>
    crate::client::async_::Params<
        'c,
        'a,
        's,
        ProvisionUserByIdentityParams<T1, T2, T3, T4>,
        ProvisionUserByIdentityQuery<'c, 'a, 's, C, ProvisionUserByIdentity, 4>,
        C,
    > for ProvisionUserByIdentityStmt
{
    fn params(
        &'s self,
        client: &'c C,
        params: &'a ProvisionUserByIdentityParams<T1, T2, T3, T4>,
    ) -> ProvisionUserByIdentityQuery<'c, 'a, 's, C, ProvisionUserByIdentity, 4> {
        self.bind(
            client,
            &params.name,
            &params.email,
            &params.issuer,
            &params.subject,
        )
    }
}
pub struct DeleteAccountStmt(&'static str, Option<tokio_postgres::Statement>);
pub fn delete_account() -> DeleteAccountStmt {
    DeleteAccountStmt(
        "WITH deleted_products AS ( DELETE FROM products WHERE user_id = $1 ) DELETE FROM users WHERE id = $1",
        None,
    )
}
impl DeleteAccountStmt {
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
    ) -> Result<u64, tokio_postgres::Error> {
        client.execute(self.0, &[id]).await
    }
}
