# Upgrade guide

This guide records breaking API changes, default behavior changes, and notable migrations between releases of Laravel for Rust (`laravel-rust`).

When upgrading across multiple versions, apply each version section between your previous version and your target version in order from oldest to newest.

---

<a name="unreleased"></a>
## Unreleased

### Breaking API changes

#### Model queries check their typed columns

A model query now checks its typed columns when it compiles: every column must belong to the query's model or to a model the query joined, aggregates and grouped columns must agree, and a selection gives the rows their types. The [models guide](models.md#what-the-compiler-checks) lists the checks. A query that filters, orders, and limits one model compiles unchanged, and one that groups may not, as described below. So do `db::table` queries, columns named by strings, `col(..)`, and `db::raw!`, which are not checked.

**What to search for:** `Condition` as the type of a scope or of a helper that compares typed columns, `.join("` or `.left_join("` followed by another model's typed columns, `db::exists(` around a model query, `RelationCount`, and `.group_by(` on a model query.

```rust
// Before
impl Post {
    fn popular() -> Condition {
        Post::votes.gt(100)
    }
}

let comments = Comment::query()
    .join("posts", col("posts.id").eq(Comment::post_id))
    .filter(Post::featured.eq(true));
```

```rust
// After
impl Post {
    fn popular() -> Predicate<Post> {
        Post::votes.gt(100)
    }
}

let comments = Comment::query()
    .join(Post::query(), Post::id.eq(Comment::post_id))
    .filter(Post::featured.eq(true));
```

Make these changes where your application does the following:

- **Names `db::Condition` for a condition built from typed columns.** A typed column's comparison now returns `db::Predicate<Model>`. Change the return type of scopes, and of closures and variables that name the type, from `Condition` to `Predicate<Post>`. A condition that compares two columns with each other needs `.scoped()` to take that type. To keep an untyped `Condition`, call `.unchecked()`.
- **Joins a table by name, then reads its typed columns.** A table named by a string adds no model to the query. Join the model's query instead, as above.
- **Combines conditions on two different models with `&` or `|`.** Use `.and(..)` or `.or(..)`, as in `Post::popular().and(User::country.eq("FR"))`.
- **Collects typed and untyped conditions in one array.** The items must share a type: conditions on one model do, once `.scoped()` gives a comparison of two columns that type, and `.unchecked()` turns a typed condition into a `Condition` for a list that mixes both.
- **Passes a condition on another model to `has_where`, `doesnt_have_where`, `exists_where`, or `count_where`.** The condition must read the related model, or the model that a through relationship goes through.
- **Names `model::RelationCount`.** The type is now `RelationCount<Model>`, where the model is the one that has the relationship, and its comparisons return `Predicate<Model>`.
- **Names `db::Builder<Post>` for the query of a through relationship.** The relation method now returns `Builder<Deployment, Tables![Deployment, Environment]>`, a query that also reads the intermediate model. Let the compiler infer the type, or name it with `laravel::db::typed::Tables`.
- **Passes a model query to `db::exists` where a `Condition` is expected.** `db::exists` of a model query returns a typed condition. Call `.unchecked()` on it, or pass it to a model query's `filter` directly.
- **Reads the outer query's typed columns in a subquery.** Name the outer model with `correlated`, as in `Order::query().correlated::<User>().filter(Order::user_id.eq(User::id))`.
- **Calls `group_by` on a model query, then reads models.** The query returns models only when it groups by the model's primary key. Otherwise `select` the grouped columns and aggregates. A model query takes one `group_by`, and a typed `having` needs one. Its `group_by` takes a column, a tuple, an array, or a `Vec`, and no longer any iterator or a reference to an array. A query grouped by a column named by a string selects aggregates only. A relation's `query` closure, which loads models, doesn't group.
- **Lists several typed columns in an array.** Each column constant now has a type of its own, so `[Post::votes, Post::views]` no longer compiles. `upsert` takes a tuple instead: `(Post::votes, Post::views)`. Elsewhere, such as `db::search` and a `db::table` query's `group_by`, name the columns with strings, as in `db::search(["title", "body"], ..)`.
- **Names `model::Column<Post, i64>` as the type of a column constant.** The constant's type has a third parameter that names the column. Take `Column<Post, i64, impl laravel::db::typed::ColumnMarker>` instead.
- **Uses `expr()`, `sum()`, `count()`, or another expression of a typed column as an untyped `Expr`.** They now return a typed expression, and `asc()` and `desc()` a typed ordering. A model query and `db::table`'s `select` and `order_by` take them as they are, and `alias(..)` still names one in a selection. Elsewhere, call `.unchecked()` to get the `Expr` or the `Order`, as in `Post::votes.expr().unchecked().gt(col("threshold"))`.
- **Computes with the expressions of typed columns of two number types, or divides them.** `Post::votes.expr()`, `Post::votes.sum()`, and the like are now typed, and their arithmetic combines numbers of one type: `Post::votes.expr() + 1.5` no longer compiles for an `i64` column. Give one operand the type of the other, as in `Post::votes.read_as::<f64>() + 1.5`. Only whole numbers have a remainder, which is an `Option`, and a typed expression has no quotient: call `.unchecked()` on it and divide the untyped expression, as in `Post::votes.expr().unchecked() / 2`.
- **Compares a relationship's count with a column or an expression.** `User::posts.count().ge(..)` takes a number.
- **Passes `impl IntoCondition` to a model query's `filter` in a generic function.** Take `Predicate<Model>` for typed conditions, or `Condition` for untyped ones.

### Behavioral changes and optional cleanups

- **Fallbacks handle only `GET` and `HEAD`.** Any other request to an unknown URI, such as a form posted to a page that doesn't exist, now gets a `404` without running the fallback or its middleware, so it no longer gets a `419` from `PreventRequestForgery`. If a fallback must accept other methods, such as one that forwards requests to another application, register it with `route.any("/{*path}", ..)` instead.
- **Laravel answers unknown API URIs with a JSON `404`.** When your application registers API routes, Laravel registers a fallback under the API prefix, so a request for a URI such as `/api/missing` gets `{"message":"Not Found"}` without starting a session. A fallback in `src/routes/api.rs` still takes its place. `route:list` now lists `/api/{fallback}`.
- **API routes answer a wrong method with a JSON `405`.** A request such as `POST /api/version` for a `GET` route now gets `{"message":"Method Not Allowed"}` instead of an HTML page.
- **Remove the fallback workarounds (optional).** Remove `.without_middleware::<PreventRequestForgery>()` from the fallback in `src/routes/web.rs`, and remove `route.fallback(async || laravel::abort(404))` from `src/routes/api.rs`:

```rust
// Before
route
    .fallback(async || laravel::abort(404))
    .without_middleware::<PreventRequestForgery>();

// After
route.fallback(async || laravel::abort(404));
```

---

<a name="v0-2-0"></a>
## v0.2.0

### Breaking API changes

#### Declare `laravel::db::migrations!` at module level

`laravel::db::migrations!` has moved from an expression-position macro (`laravel::db::migrations!("database/migrations")`) to a module-level declaration (`laravel::db::migrations!(fn migrations = "database/migrations");`) that defines a function returning `Migrations`. Moving the generated migration modules out of function bodies lets `rust-analyzer` index your migration files for completion, hover, go-to-definition, and inline diagnostics without `E0583` path errors.

**What to search for:** `migrations!(` across `src/` (especially `src/app.rs`, service providers implementing `ServiceProvider::register`, and any custom test helpers).

```rust
// Before (src/app.rs)
pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_schema(laravel::db::schema!("database/schema"))
        // ...
}
```

```rust
// After (src/app.rs)
laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        // ...
}
```

Update service providers that register package or module migrations in the same way:

```rust
// Before (service provider)
impl ServiceProvider for BillingServiceProvider {
    fn register(&self, app: &mut Registrar) {
        app.migrations().add(laravel::db::migrations!("database/migrations"));
    }
}
```

```rust
// After (service provider)
laravel::db::migrations!(fn migrations = "database/migrations");

impl ServiceProvider for BillingServiceProvider {
    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
    }
}
```

You may add a visibility modifier (`pub fn migrations = "..."` or `pub(crate) fn migrations = "..."`) if you need to call the generated function from another module. `laravel::db::schema!("database/schema")` did not change.

---

### Behavioral changes and optional cleanups

- **Sticky database connections default to `true`.** Requests, console commands, and queued jobs that write to a database connection with read replicas now automatically read from the writer for the remainder of that unit of work. `first_or_create` and `update_or_create` also pin their initial lookup to the write connection. Set `DB_STICKY=false` (or call `.sticky(false)` on a `ConnectionConfig`) if your application intentionally relies on non-sticky reads.
- **Zero `Decimal` values preserve their scale when displayed or serialized.** A `Decimal` holding zero with a positive scale (such as a `DECIMAL(10, 2)` column holding `0.00`) now formats and serializes as `"0.00"` rather than `"0"`. Zero values with scale `0` still format as `"0"`. Check any tests or JSON snapshots asserting stringified zero decimals.
- **JSON key byte budget scales with `LimitBody`.** For JSON request bodies, the cumulative length of all keys (each counted with its parent prefixes) is now capped at ten times the route's `LimitBody` (20 MB at the default 2 MB limit; uncapped under `LimitBody::none()`), returning `413 Content Too Large` when exceeded. Validation error payloads are also capped at 256 KB of cumulative error bytes alongside the 1,000-field limit (always keeping at least the first error).
- **Database queue `jobs` table index changed to `(queue, id)` (optional).** `laravel::queue::tables!()` now creates a composite index on `("queue", "id")` instead of a single-column index on `"queue"` for faster ordered PostgreSQL queue polling. Existing PostgreSQL applications using the database queue driver may add a new migration indexing `jobs (queue, id)`.
