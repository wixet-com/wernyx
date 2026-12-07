//! The owner of a user's resources, built only from the authenticated user.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use wx_api::{auth::AuthenticatedUser, uuid::Uuid};

/// The authenticated user as the owner of the resources an operation reaches.
///
/// It is built only from an authenticated user, with [`Owner::of`]: there is no conversion
/// from a `Uuid` and no `Deserialize`, so an id from the path, the query or the body cannot
/// become an owner by mistake; it does not compile. Repositories take it to scope their SQL
/// (`WHERE user_id = $owner`) and read the id with [`Owner::id`].
///
/// ```
/// # #[derive(Clone)] struct User { id: wx_api::uuid::Uuid }
/// # impl wx_api::auth::AuthenticatedUser for User {
/// #     fn id(&self) -> wx_api::uuid::Uuid { self.id }
/// #     fn email(&self) -> &str { "" }
/// # }
/// use std::sync::Arc;
/// use wx_resource::Owner;
///
/// let user = Arc::new(User { id: wx_api::uuid::Uuid::from_u128(7) });
/// let owner = Owner::of(&*user);
/// assert_eq!(owner.id(), user.id);
/// ```
///
/// ```compile_fail
/// # use wx_resource::Owner;
/// let owner: Owner = wx_api::uuid::Uuid::nil().into(); // error: only from the user
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Owner(Uuid);

impl Owner {
    /// The user as owner.
    pub fn of<U: AuthenticatedUser>(user: &U) -> Self {
        Self(user.id())
    }

    /// The owner's id, for the repository's SQL.
    pub fn id(self) -> Uuid {
        self.0
    }
}

/// A listing's filters scoped to their owner: what the cursor of an owned listing is bound to.
///
/// [`Crud::list`](crate::crud::Crud::list) builds it from the authenticated [`Owner`] and the
/// client's filters, so a cursor issued to one user is rejected for another one, and a
/// repository reads the owner from it instead of from the filters.
///
/// It deserializes only to check a signed cursor against the current request: the cursor's
/// owner is compared with the authenticated one, never used instead of it. Do not use it as
/// the input of an operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scoped<F> {
    owner: Owner,
    filters: F,
}

impl<F> Scoped<F> {
    pub fn new(owner: Owner, filters: F) -> Self {
        Self { owner, filters }
    }

    pub fn owner(&self) -> Owner {
        self.owner
    }

    pub fn filters(&self) -> &F {
        &self.filters
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScopedFields<F> {
    owner: Uuid,
    filters: F,
}

impl<F: Serialize> Serialize for Scoped<F> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ScopedFields {
            owner: self.owner.0,
            filters: &self.filters,
        }
        .serialize(serializer)
    }
}

impl<'de, F: Deserialize<'de>> Deserialize<'de> for Scoped<F> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let ScopedFields { owner, filters } = ScopedFields::deserialize(deserializer)?;
        Ok(Self {
            owner: Owner(owner),
            filters,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct User(Uuid);

    impl AuthenticatedUser for User {
        fn id(&self) -> Uuid {
            self.0
        }
        fn email(&self) -> &str {
            ""
        }
    }

    #[test]
    fn scoped_filters_keep_the_owner_through_the_cursor() {
        let owner = Owner::of(&User(Uuid::from_u128(5)));
        let scoped = Scoped::new(owner, Some("lamp".to_owned()));
        let json = serde_json::to_value(&scoped).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "owner": Uuid::from_u128(5), "filters": "lamp" })
        );
        let back: Scoped<Option<String>> = serde_json::from_value(json).unwrap();
        assert_eq!(back, scoped);
        assert!(
            serde_json::from_value::<Scoped<Option<String>>>(serde_json::json!({
                "owner": Uuid::nil(), "filters": null, "extra": 1,
            }))
            .is_err()
        );
    }
}
