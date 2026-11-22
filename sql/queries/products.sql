--! create_product
INSERT INTO products (user_id, name, description)
VALUES (:user_id, :name, :description)
RETURNING id, user_id, name, description;

--! delete_product_by_id
DELETE FROM products
WHERE id = :id AND user_id = :user_id;

--! list_products_by_id_asc
WITH filtered AS NOT MATERIALIZED (
    SELECT id, user_id, name, description FROM products
    WHERE user_id = :user_id
      AND strpos(lower(name), lower(:filter_name::text)) > 0
)
SELECT id, user_id, name, description FROM (
    (SELECT * FROM filtered
     WHERE :has_after::boolean AND id > :after_id::uuid
     ORDER BY id ASC LIMIT :page_limit::bigint)
    UNION ALL
    (SELECT * FROM filtered
     WHERE NOT :has_after::boolean
     ORDER BY id ASC LIMIT :page_limit::bigint)
) page
ORDER BY id ASC;

--! list_products_by_id_desc
WITH filtered AS NOT MATERIALIZED (
    SELECT id, user_id, name, description FROM products
    WHERE user_id = :user_id
      AND strpos(lower(name), lower(:filter_name::text)) > 0
)
SELECT id, user_id, name, description FROM (
    (SELECT * FROM filtered
     WHERE :has_after::boolean AND id < :after_id::uuid
     ORDER BY id DESC LIMIT :page_limit::bigint)
    UNION ALL
    (SELECT * FROM filtered
     WHERE NOT :has_after::boolean
     ORDER BY id DESC LIMIT :page_limit::bigint)
) page
ORDER BY id DESC;

--! list_products_by_name_asc
WITH filtered AS NOT MATERIALIZED (
    SELECT id, user_id, name, description FROM products
    WHERE user_id = :user_id
      AND strpos(lower(name), lower(:filter_name::text)) > 0
)
SELECT id, user_id, name, description FROM (
    (SELECT * FROM filtered
     WHERE :has_after::boolean AND (name, id) > (:after_name::text, :after_id::uuid)
     ORDER BY name ASC, id ASC LIMIT :page_limit::bigint)
    UNION ALL
    (SELECT * FROM filtered
     WHERE NOT :has_after::boolean
     ORDER BY name ASC, id ASC LIMIT :page_limit::bigint)
) page
ORDER BY name ASC, id ASC;

--! list_products_by_name_desc
WITH filtered AS NOT MATERIALIZED (
    SELECT id, user_id, name, description FROM products
    WHERE user_id = :user_id
      AND strpos(lower(name), lower(:filter_name::text)) > 0
)
SELECT id, user_id, name, description FROM (
    (SELECT * FROM filtered
     WHERE :has_after::boolean AND (name, id) < (:after_name::text, :after_id::uuid)
     ORDER BY name DESC, id DESC LIMIT :page_limit::bigint)
    UNION ALL
    (SELECT * FROM filtered
     WHERE NOT :has_after::boolean
     ORDER BY name DESC, id DESC LIMIT :page_limit::bigint)
) page
ORDER BY name DESC, id DESC;
