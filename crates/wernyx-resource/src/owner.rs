//! The owner of a user's resources, built only from the authenticated user.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use wernyx::{auth::AuthenticatedUser, uuid::Uuid};

/// The authenticated user as the owner of the resources an operation reaches.
///
/// It is built only from an authenticated user, with [`Owner::of`]: there is no conversion
/// from a `Uuid` and no `Deserialize`, so an id from the path, the query or the body cannot
/// become an owner by mistake; it does not compile. Repositories take it to scope their SQL
/// (`WHERE user_id = $owner`) and read the id with [`Owner::id`].
///
/// ```
/// # #[derive(Clone)] struct User { id: wernyx::uuid::Uuid }
/// # impl wernyx::auth::AuthenticatedUser for User {
/// #     fn id(&self) -> wernyx::uuid::Uuid { self.id }
/// #     fn email(&self) -> &str { "" }
/// # }
/// use std::sync::Arc;
/// use wernyx_resource::Owner;
///
/// let user = Arc::new(User { id: wernyx::uuid::Uuid::from_u128(7) });
/// let owner = Owner::of(&*user);
/// assert_eq!(owner.id(), user.id);
/// ```
///
/// ```compile_fail
/// # use wernyx_resource::Owner;
/// let owner: Owner = wernyx::uuid::Uuid::nil().into(); // error: only from the user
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

/// A nested listing's filters scoped to their owner and their parent: what the cursor of a
/// listing under a parent (`/products/{product_id}/variants`) is bound to.
///
/// [`Crud::list_in`](crate::crud::Crud::list_in) builds it from the authenticated [`Owner`], the
/// parent's id from the path and the client's filters, so a cursor issued for one parent or one
/// user is rejected for another one. Like [`Scoped`], it deserializes only to check a signed
/// cursor against the current request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedIn<F> {
    owner: Owner,
    parent: Uuid,
    filters: F,
}

impl<F> ScopedIn<F> {
    pub fn new(owner: Owner, parent: Uuid, filters: F) -> Self {
        Self {
            owner,
            parent,
            filters,
        }
    }

    pub fn owner(&self) -> Owner {
        self.owner
    }

    /// The parent's id, from the path: the repository checks that it belongs to the owner.
    pub fn parent(&self) -> Uuid {
        self.parent
    }

    pub fn filters(&self) -> &F {
        &self.filters
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScopedInFields<F> {
    owner: Uuid,
    parent: Uuid,
    filters: F,
}

impl<F: Serialize> Serialize for ScopedIn<F> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ScopedInFields {
            owner: self.owner.0,
            parent: self.parent,
            filters: &self.filters,
        }
        .serialize(serializer)
    }
}

impl<'de, F: Deserialize<'de>> Deserialize<'de> for ScopedIn<F> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let ScopedInFields {
            owner,
            parent,
            filters,
        } = ScopedInFields::deserialize(deserializer)?;
        Ok(Self {
            owner: Owner(owner),
            parent,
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

    #[test]
    fn nested_filters_keep_the_owner_and_the_parent_through_the_cursor() {
        let owner = Owner::of(&User(Uuid::from_u128(5)));
        let scoped = ScopedIn::new(owner, Uuid::from_u128(9), Some("red".to_owned()));
        let json = serde_json::to_value(&scoped).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "owner": Uuid::from_u128(5), "parent": Uuid::from_u128(9), "filters": "red",
            })
        );
        let back: ScopedIn<Option<String>> = serde_json::from_value(json).unwrap();
        assert_eq!(back, scoped);
        assert_ne!(
            back,
            ScopedIn::new(owner, Uuid::from_u128(8), Some("red".to_owned())),
            "another parent is another scope"
        );
    }
}
