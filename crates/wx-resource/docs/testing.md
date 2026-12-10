# Testing an owned resource

[`testing::OwnedResource`](crate::testing::OwnedResource) (feature `test-util`, in `[dev-dependencies]`) checks what every resource owned by the user must guarantee, over all its REST operations and MCP tools, with one test per module. Before it, each module copied the same checks for each operation: `401` without a token, the other user's `404`, `user_id` in the body, the cursor of another account, `mcp:write`. A new operation was safe only if someone remembered to copy them again. Why it works this way: `docs/decisions/0004-owned-resource-contract.md`.

```toml
[dev-dependencies]
wx-resource = { git = "https://github.com/wixet-com/wixet-api", rev = "…", features = ["test-util"] }
wx-api = { git = "https://github.com/wixet-com/wixet-api", rev = "…", features = ["mcp", "test-util"] }
```

```rust,ignore
#[tokio::test]
async fn products_meet_the_owned_resource_contract() {
    let repository = FakeRepository::default();
    let signer = CursorSigner::from_key([7; 32]);
    let checked = OwnedResource::new("/products", user(USER_A), user(USER_B), move |auth| {
        router::endpoints(repository.clone(), signer.clone(), auth)
    })
    .create(json!({ "name": "Keyboard", "description": "Mechanical" }))
    .update(json!({ "name": "Keyboard TKL" }))
    .check()
    .await;
    // No operation or tool was left out: six routes need a user, five tools.
    let rest = checked.iter().filter(|c| c.ends_with("403 unlinked")).count();
    let tools = checked
        .iter()
        .filter(|c| c.contains(": needs mcp:write") || c.contains(": works with mcp:read"))
        .count();
    assert_eq!((rest, tools), (6, 5), "{checked:#?}");
}
```

- The closure builds the module's real routes and tools (`router::endpoints`, `wx_api::mcp::Endpoints`) with the authentication the kit passes (anonymous, unlinked, each of the two users). Every call shares one fake repository, so what one user creates is what the other must not reach. The tools are checked when the module has any.
- The operations are found in the router's OpenAPI: the collection (`GET` list, `POST` create) and the item below it (`GET`, `PATCH`/`PUT`, `DELETE`). The tools are the operations' namesakes (`create_product`), and the update tool's input field (`changes`) is read from its schema. A new operation or tool is checked without changing the test.
- `create` and `update` are valid bodies; the kit adds `id`, `user_id`, `owner_id` and `owner` to them to check they are rejected.
- A nested collection gives its path with the parent's parameter and a parent of each user, already in the fake repository: `OwnedResource::new("/products/{product_id}/variants", …).parent(OWNER_PRODUCT, OTHER_PRODUCT)`. The kit also checks that the other user gets `404` listing or creating under the owner's parent, that a missing parent is `404`, that the parent's id is rejected in a body, and that the owner's cursor is rejected under another parent. Its items are at the last segment (`/variants/{id}`).
- `check` panics with the failing check (`GET /products/… by the other user: left 200, right 404`) and returns what it checked, so the test can assert that nothing was left out.

The table of checks is in the rustdoc of `OwnedResource`. For modules that are not owned resources, `wx_api::auth::testing::assert_user_required(|auth| router::endpoints(…, auth).into_router())` runs only the authentication part: every operation that requires a user answers `401` anonymous and `403` unlinked.

## What stays in the module's tests

The kit checks ownership and authorization, which are the same for every resource. The module still tests its own rules:

- validation and normalization of its input (lengths, trimming, blank values in `PATCH`);
- its filters and orders, and their continuation (`?sort=name&name=al`);
- business errors (`409`, a parent `in_use`), rules beyond ownership and their order with respect to the repository;
- tool annotations it chose (`mcp(additive)`, `mcp(idempotent)`) and validation errors under the input's name (`changes.name`);
- the real SQL against PostgreSQL, including owner isolation in every query.
