--! create_product
INSERT INTO products (user_id, name, description)
VALUES (:user_id, :name, :description)
RETURNING id, user_id, name, description;

--! delete_product_by_id
DELETE FROM products
WHERE id = :id AND user_id = :user_id;

--! list_products_by_id_asc
SELECT id, user_id, name, description FROM products
WHERE user_id = :user_id
  AND strpos(lower(name), lower(:filter_name::text)) > 0
  AND (NOT :has_after::boolean OR id > :after_id::uuid)
ORDER BY id ASC
LIMIT :page_limit::bigint;

--! list_products_by_id_desc
SELECT id, user_id, name, description FROM products
WHERE user_id = :user_id
  AND strpos(lower(name), lower(:filter_name::text)) > 0
  AND (NOT :has_after::boolean OR id < :after_id::uuid)
ORDER BY id DESC
LIMIT :page_limit::bigint;

--! list_products_by_name_asc
SELECT id, user_id, name, description FROM products
WHERE user_id = :user_id
  AND strpos(lower(name), lower(:filter_name::text)) > 0
  AND (NOT :has_after::boolean OR (name, id) > (:after_name::text, :after_id::uuid))
ORDER BY name ASC, id ASC
LIMIT :page_limit::bigint;

--! list_products_by_name_desc
SELECT id, user_id, name, description FROM products
WHERE user_id = :user_id
  AND strpos(lower(name), lower(:filter_name::text)) > 0
  AND (NOT :has_after::boolean OR (name, id) < (:after_name::text, :after_id::uuid))
ORDER BY name DESC, id DESC
LIMIT :page_limit::bigint;
