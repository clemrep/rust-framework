//! Typed columns, such as `User::email` as a `Column<User, String>`.

use std::fmt;
use std::marker::PhantomData;

use super::Model;
use super::typed::{ColumnType, JsonValue, Like, Num, Operand, OrderBy, Predicate, Typed};
use crate::db::typed::{Against, Aggregated, Aliased, Facts, Lit, Merge, Merged, OfColumn, Unnamed};
use crate::db::{
    Builder, Condition, Decode, Direction, Expr, InOrderOfColumn, IntoColumn, IntoExpr, Json, JsonElement, Order,
    OrderColumn, Selection, Value, Vector, col,
};
use crate::time::{Timestamp, ZonedDateTime, civil};

/// A column of model `M` whose values have type `T`, such as `User::email`.
///
/// `#[model]` adds a column for each field. A column works wherever a query takes a column, such
/// as `order_by`, `add_select`, and `pluck`, and the query qualifies it with the model's table.
/// Its comparisons only accept values of the column's type:
///
/// ```no_run
/// # async fn example() -> laravel::Result<()> {
/// use laravel::model::model;
/// use laravel::time::Timestamp;
///
/// #[model]
/// pub struct Post {
///     pub id: i64,
///     pub title: String,
///     pub votes: i64,
///     pub published_at: Option<Timestamp>,
///     pub created_at: Timestamp,
///     pub updated_at: Timestamp,
/// }
///
/// let posts = Post::query()
///     .filter(Post::title.starts_with("Laravel") & Post::votes.ge(10))
///     .filter(!Post::published_at.is_null() & Post::updated_at.gt(Post::created_at))
///     .order_by(Post::votes.desc())
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
///
/// Comparing with a value of another type doesn't compile:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64 }
/// let condition = User::id.eq("x");
/// ```
///
/// A comparison or `is_in` also accepts a single-column subquery, such as a model query narrowed
/// with [`Builder::select_column`](crate::db::Builder::select_column) or a `db::table` query:
///
/// ```no_run
/// # async fn example() -> laravel::Result<()> {
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64, pub active: bool }
/// # #[model] pub struct Post { pub id: i64, pub user_id: i64, pub votes: i64 }
/// let active = User::query().filter(User::active.eq(true)).select_column(User::id);
/// let average = Post::query().select_column(Post::votes.avg());
///
/// let posts = Post::query()
///     .filter(Post::user_id.is_in(active) & Post::votes.gt(average))
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
///
/// A model query selects every column, so it isn't a subquery:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64 }
/// let condition = User::id.is_in(User::query());
/// ```
///
/// A list of another type doesn't compile either:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64 }
/// let condition = User::id.is_in(["x"]);
/// ```
///
/// Only a column of an `Option` type has `is_null`:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64, pub name: String }
/// let condition = User::name.is_null();
/// ```
///
/// Only a text column has `like`, `starts_with`, `ends_with`, and `contains`:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64, pub votes: i64 }
/// let condition = User::votes.contains("1");
/// ```
pub struct Column<M, T, C = Unnamed> {
    table: &'static str,
    name: &'static str,
    get: fn(&M) -> &T,
    get_mut: fn(&mut M) -> &mut T,
    model: Marker<M, T, C>,
}

/// The facts of a condition that compares a column of `M` with what reads `F`.
type Compared<M, F> = <F as Against<M>>::Out;

/// The facts of a condition that compares a column of `M` with the bounds `L` and `H`.
type Between<M, L, H, T> = Compared<M, Merged<<L as ComparableTo<T>>::Facts, <H as ComparableTo<T>>::Facts>>;

/// The model, the type, and the name of a column.
type Marker<M, T, C> = PhantomData<fn() -> (M, T, C)>;

impl<M, T, C> Clone for Column<M, T, C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M, T, C> Copy for Column<M, T, C> {}

impl<M, T, C> fmt::Debug for Column<M, T, C> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("Column").field(&self.name).finish()
    }
}

impl<M, T, C> Column<M, T, C> {
    #[doc(hidden)]
    pub const fn __new(
        table: &'static str,
        name: &'static str,
        get: fn(&M) -> &T,
        get_mut: fn(&mut M) -> &mut T,
    ) -> Self {
        Self {
            table,
            name,
            get,
            get_mut,
            model: PhantomData,
        }
    }

    /// Returns the column's name, without the table.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Returns the model's value for this column.
    #[doc(hidden)]
    pub fn get<'a>(&self, model: &'a M) -> &'a T {
        (self.get)(model)
    }

    #[doc(hidden)]
    pub fn __get_mut<'a>(&self, model: &'a mut M) -> &'a mut T {
        (self.get_mut)(model)
    }

    /// Returns the column without the type that names it, as the framework stores a model's key.
    #[doc(hidden)]
    #[must_use]
    pub const fn __unnamed(self) -> Column<M, T> {
        Column {
            table: self.table,
            name: self.name,
            get: self.get,
            get_mut: self.get_mut,
            model: PhantomData,
        }
    }

    /// Returns the column of the alias `A`, which reads the same table under the name `table`.
    #[doc(hidden)]
    #[must_use]
    pub const fn __aliased<A>(self, table: &'static str) -> Column<A, T, Aliased<C>> {
        Column {
            table,
            name: self.name,
            get: absent,
            get_mut: absent_mut,
            model: PhantomData,
        }
    }

    /// Returns the column as an untyped expression qualified with its table, which the framework
    /// builds its own queries with.
    #[doc(hidden)]
    #[must_use]
    pub fn __expr(self) -> Expr {
        Expr::qualified(self.table, self.name)
    }

    fn untyped(self) -> Expr {
        self.__expr()
    }
}

// An alias is a type without values, so nothing reads a value through its columns.
fn absent<A, T>(_: &A) -> &T {
    unreachable!("an alias holds no row")
}

fn absent_mut<A, T>(_: &mut A) -> &mut T {
    unreachable!("an alias holds no row")
}

impl<M, T, C> Column<M, T, C> {
    /// Returns the column as a typed expression qualified with its table, such as
    /// `"users"."email"`.
    #[must_use]
    pub fn expr(self) -> Typed<T, OfColumn<M, C>> {
        Typed::new(self.untyped())
    }

    /// Matches rows where the column equals `value`.
    ///
    /// On a column of an `Option` type, `eq(None)` matches rows where the column is NULL.
    pub fn eq<V: ComparableTo<T>>(self, value: V) -> Predicate<<V::Facts as Against<M>>::Out>
    where
        V::Facts: Against<M>,
        T: Send + Sync + 'static,
    {
        Predicate::new(self.expr().eq(value).unchecked())
    }

    /// Matches rows where the column doesn't equal `value`.
    ///
    /// On a column of an `Option` type, `ne(None)` matches rows where the column isn't NULL.
    pub fn ne<V: ComparableTo<T>>(self, value: V) -> Predicate<<V::Facts as Against<M>>::Out>
    where
        V::Facts: Against<M>,
    {
        Predicate::new(self.expr().ne(value).unchecked())
    }

    /// Matches rows where the column differs from `value`, treating NULL as a value of its own.
    ///
    /// Unlike [`Self::ne`], a NULL column matches when `value` isn't NULL. Negate the condition
    /// with `!` for a null-safe equality check where NULL matches NULL.
    pub fn is_distinct_from<V: ComparableTo<T>>(self, value: V) -> Predicate<<V::Facts as Against<M>>::Out>
    where
        V::Facts: Against<M>,
    {
        Predicate::new(self.expr().is_distinct_from(value).unchecked())
    }

    /// Matches rows where the column is less than `value`.
    pub fn lt<V: ComparableTo<T>>(self, value: V) -> Predicate<<V::Facts as Against<M>>::Out>
    where
        V::Facts: Against<M>,
    {
        Predicate::new(self.expr().lt(value).unchecked())
    }

    /// Matches rows where the column is less than or equal to `value`.
    pub fn le<V: ComparableTo<T>>(self, value: V) -> Predicate<<V::Facts as Against<M>>::Out>
    where
        V::Facts: Against<M>,
    {
        Predicate::new(self.expr().le(value).unchecked())
    }

    /// Matches rows where the column is greater than `value`.
    pub fn gt<V: ComparableTo<T>>(self, value: V) -> Predicate<<V::Facts as Against<M>>::Out>
    where
        V::Facts: Against<M>,
    {
        Predicate::new(self.expr().gt(value).unchecked())
    }

    /// Matches rows where the column is greater than or equal to `value`.
    pub fn ge<V: ComparableTo<T>>(self, value: V) -> Predicate<<V::Facts as Against<M>>::Out>
    where
        V::Facts: Against<M>,
    {
        Predicate::new(self.expr().ge(value).unchecked())
    }

    /// Matches rows where the column equals one of `values`, or one of the rows of a subquery. An
    /// empty list matches no rows.
    pub fn is_in<L: ComparableList<T>>(self, values: L) -> Predicate<<L::Facts as Against<M>>::Out>
    where
        L::Facts: Against<M>,
    {
        Predicate::new(self.expr().is_in(values).unchecked())
    }

    /// Matches rows where the column doesn't equal any of `values`, or any of the rows of a
    /// subquery. An empty list matches every row.
    pub fn is_not_in<L: ComparableList<T>>(self, values: L) -> Predicate<<L::Facts as Against<M>>::Out>
    where
        L::Facts: Against<M>,
    {
        Predicate::new(self.expr().is_not_in(values).unchecked())
    }

    /// Matches rows where the column is between `low` and `high`, including both ends.
    pub fn between<L: ComparableTo<T>, H: ComparableTo<T>>(self, low: L, high: H) -> Predicate<Between<M, L, H, T>>
    where
        L::Facts: Merge<H::Facts>,
        Merged<L::Facts, H::Facts>: Against<M>,
    {
        Predicate::new(self.untyped().between(low.into_expr(), high.into_expr()))
    }

    /// Orders by this column, smallest first.
    pub fn asc(self) -> OrderBy<M>
    where
        T: Decode,
    {
        OrderBy::new(self.expr().asc().unchecked())
    }

    /// Orders by this column, largest first.
    pub fn desc(self) -> OrderBy<M>
    where
        T: Decode,
    {
        OrderBy::new(self.expr().desc().unchecked())
    }

    /// Orders by this column in the given direction, such as one parsed from a request.
    pub fn order(self, direction: Direction) -> OrderBy<M>
    where
        T: Decode,
    {
        OrderBy::new(self.expr().order(direction).unchecked())
    }

    /// Returns this column as an expression of another type, as [`Typed::read_as`] does.
    #[must_use]
    pub fn read_as<U: ColumnType>(self) -> Typed<Like<T, U::Base>, OfColumn<M, C>>
    where
        T: ColumnType,
    {
        self.expr().read_as::<U>()
    }

    /// Counts rows with a non-null value in this column (`COUNT(column)`).
    #[must_use]
    pub fn count(self) -> Typed<u64, Aggregated<OfColumn<M, C>>> {
        self.expr().count()
    }

    /// Counts distinct non-null values in this column (`COUNT(DISTINCT column)`).
    #[must_use]
    pub fn count_distinct(self) -> Typed<u64, Aggregated<OfColumn<M, C>>> {
        self.expr().count_distinct()
    }

    /// Sums the values of this column (`SUM(column)`), which is NULL over no rows.
    #[must_use]
    pub fn sum(self) -> Typed<Option<T::Sum>, Aggregated<OfColumn<M, C>>>
    where
        T: super::Numeric,
    {
        self.expr().sum()
    }

    /// Averages the values of this column (`AVG(column)`), which is NULL over no rows.
    #[must_use]
    pub fn avg(self) -> Typed<Option<f64>, Aggregated<OfColumn<M, C>>>
    where
        T: super::Numeric,
    {
        self.expr().avg()
    }

    /// Returns the smallest value of this column (`MIN(column)`), which is NULL over no rows.
    #[must_use]
    pub fn min(self) -> Typed<Option<T::Value>, Aggregated<OfColumn<M, C>>>
    where
        T: super::Ordered,
    {
        self.expr().min()
    }

    /// Returns the largest value of this column (`MAX(column)`), which is NULL over no rows.
    #[must_use]
    pub fn max(self) -> Typed<Option<T::Value>, Aggregated<OfColumn<M, C>>>
    where
        T: super::Ordered,
    {
        self.expr().max()
    }
}

impl<M, T, C> Column<M, Option<T>, C> {
    /// Matches rows where the column is NULL. Use [`is_not_null`](Self::is_not_null) or negate the
    /// condition with `!` to match rows where the column isn't NULL.
    #[must_use]
    pub fn is_null(self) -> Predicate<M> {
        Predicate::new(self.expr().is_null().unchecked())
    }

    /// Matches rows where the column isn't NULL.
    #[must_use]
    pub fn is_not_null(self) -> Predicate<M> {
        Predicate::new(self.expr().is_not_null().unchecked())
    }
}

/// Conditions that compare a `Timestamp` or `Option<Timestamp>` column with
/// [`laravel::now()`](crate::now).
///
/// Each method reads the application's clock when you call it, so a test that
/// [travels](crate::Application::travel) in time changes the result. A NULL value meets neither a
/// condition nor its negation.
///
/// ```no_run
/// # async fn example() -> laravel::Result<()> {
/// use laravel::model::model;
/// use laravel::time::Timestamp;
///
/// #[model]
/// pub struct Invoice {
///     pub id: i64,
///     pub paid_at: Option<Timestamp>,
///     pub due_at: Timestamp,
/// }
///
/// let overdue = Invoice::query()
///     .filter(Invoice::due_at.is_past() & Invoice::paid_at.is_null())
///     .get()
///     .await?;
///
/// let due_today = Invoice::query().filter(Invoice::due_at.is_today()).get().await?;
///
/// let due_later = Invoice::query()
///     .filter(!Invoice::due_at.is_before_today())
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
///
/// A column of another type doesn't have these methods:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64, pub name: String }
/// let condition = User::name.is_past();
/// ```
impl<M, T, C> Column<M, T, C>
where
    ZonedDateTime: ComparableTo<T>,
{
    /// Matches rows where the column is earlier than now. Negate the condition with `!` to match
    /// now or later.
    ///
    /// The condition is the same as [`Expr::is_past`].
    #[track_caller]
    #[must_use]
    pub fn is_past(self) -> Predicate<M> {
        Predicate::new(self.expr().is_past().unchecked())
    }

    /// Matches rows where the column is later than now. Negate the condition with `!` to match
    /// now or earlier.
    ///
    /// The condition is the same as [`Expr::is_future`].
    #[track_caller]
    #[must_use]
    pub fn is_future(self) -> Predicate<M> {
        Predicate::new(self.expr().is_future().unchecked())
    }

    /// Matches rows where the column falls on today's date in UTC.
    ///
    /// The condition is the same as [`Expr::is_today`].
    #[track_caller]
    #[must_use]
    pub fn is_today(self) -> Predicate<M> {
        Predicate::new(self.expr().is_today().unchecked())
    }

    /// Matches rows where the column falls on a date before today in UTC. Negate the condition
    /// with `!` to match today or later.
    #[track_caller]
    #[must_use]
    pub fn is_before_today(self) -> Predicate<M> {
        Predicate::new(self.expr().is_before_today().unchecked())
    }

    /// Matches rows where the column falls on a date after today in UTC. Negate the condition
    /// with `!` to match today or earlier.
    #[track_caller]
    #[must_use]
    pub fn is_after_today(self) -> Predicate<M> {
        Predicate::new(self.expr().is_after_today().unchecked())
    }
}

/// A column type that `like` and the other text conditions match as text.
///
/// A `String`, a `Newtype` over one, and an `Option` of either
/// implement it.
#[doc(hidden)]
pub trait __Text {}

impl __Text for String {}
impl __Text for JsonValue {}

impl<T: __Text> __Text for Option<T> {}

impl<M, T: __Text, C> Column<M, T, C> {
    /// Matches rows where the column matches `pattern`, in which `%` matches any text and `_`
    /// matches one character.
    ///
    /// PostgreSQL ignores case. MySQL and SQLite also ignore case with their default collations,
    /// but SQLite only ignores the case of ASCII letters.
    pub fn like(self, pattern: impl AsRef<str>) -> Predicate<M> {
        Predicate::new(self.expr().like(pattern).unchecked())
    }

    /// Matches rows where the column matches `pattern`, treating upper and lower case as
    /// different on every database.
    ///
    /// The condition is the same as [`Expr::like_case_sensitive`].
    pub fn like_case_sensitive(self, pattern: impl AsRef<str>) -> Predicate<M> {
        Predicate::new(self.expr().like_case_sensitive(pattern).unchecked())
    }

    /// Matches rows where the column starts with `text`.
    ///
    /// The `%` and `_` characters in `text` match only themselves. Each database ignores case the
    /// same way it does for [`Self::like`].
    pub fn starts_with(self, text: impl AsRef<str>) -> Predicate<M> {
        Predicate::new(self.expr().starts_with(text).unchecked())
    }

    /// Matches rows where the column ends with `text`.
    ///
    /// As with [`Self::starts_with`], the `%` and `_` characters in `text` match only themselves.
    pub fn ends_with(self, text: impl AsRef<str>) -> Predicate<M> {
        Predicate::new(self.expr().ends_with(text).unchecked())
    }

    /// Matches rows where the column contains `text`.
    ///
    /// As with [`Self::starts_with`], the `%` and `_` characters in `text` match only themselves.
    pub fn contains(self, text: impl AsRef<str>) -> Predicate<M> {
        Predicate::new(self.expr().contains(text).unchecked())
    }
}

/// A column type that has a calendar date (`date`, `year`, `month`, and `day`).
#[doc(hidden)]
pub trait __Date {}

impl __Date for Timestamp {}
impl __Date for ZonedDateTime {}
impl __Date for civil::Date {}
impl __Date for civil::DateTime {}
impl<T: __Date> __Date for Option<T> {}

impl<M, T: __Date + ColumnType, C> Column<M, T, C> {
    /// Returns the date part of this column, as [`Expr::date`].
    #[must_use]
    pub fn date(self) -> Typed<Like<T, civil::Date>, OfColumn<M, C>> {
        self.expr().date()
    }

    /// Returns the year of this column as an integer, as [`Expr::year`].
    #[must_use]
    pub fn year(self) -> Typed<Like<T, i64>, OfColumn<M, C>> {
        self.expr().year()
    }

    /// Returns the month of this column as an integer from 1 to 12, as [`Expr::month`].
    #[must_use]
    pub fn month(self) -> Typed<Like<T, i64>, OfColumn<M, C>> {
        self.expr().month()
    }

    /// Returns the day of the month of this column as an integer from 1 to 31, as [`Expr::day`].
    #[must_use]
    pub fn day(self) -> Typed<Like<T, i64>, OfColumn<M, C>> {
        self.expr().day()
    }
}

/// A column type that has a time of day (`time`).
#[doc(hidden)]
pub trait __Time {}

impl __Time for Timestamp {}
impl __Time for ZonedDateTime {}
impl __Time for civil::DateTime {}
impl __Time for civil::Time {}
impl<T: __Time> __Time for Option<T> {}

impl<M, T: __Time + ColumnType, C> Column<M, T, C> {
    /// Returns the time part of this column, as [`Expr::time`].
    #[must_use]
    pub fn time(self) -> Typed<Like<T, civil::Time>, OfColumn<M, C>> {
        self.expr().time()
    }
}

/// A column type stored as JSON, supporting [`Column::path`], [`Column::json_contains`], and
/// [`Column::json_length`].
#[doc(hidden)]
pub trait __Json {}

impl __Json for serde_json::Value {}
impl __Json for serde_json::Map<String, serde_json::Value> {}
impl<T> __Json for Json<T> {}
impl<T: JsonElement> __Json for Vec<T> {}
impl<T: __Json> __Json for Option<T> {}

impl<M, T: __Json, C> Column<M, T, C> {
    /// Returns an expression for the JSON value at `path` inside this column, qualified with the
    /// model's table.
    ///
    /// Separate nested object keys with `->` and index arrays with `[n]`, such as
    /// `User::preferences.path("theme")`, `User::preferences.path("notifications->email")`, or
    /// `User::preferences.path("languages[0]")`.
    #[must_use]
    pub fn path(self, path: impl AsRef<str>) -> Typed<JsonValue, OfColumn<M, C>> {
        let path = path.as_ref().trim_start_matches("->");
        Typed::new(col(format!("{}.{}->{path}", self.table, self.name)))
    }

    /// Matches rows where this JSON column contains `value`, as [`Expr::json_contains`].
    pub fn json_contains<'a>(self, value: impl Into<Value<'a>>) -> Predicate<M> {
        Predicate::new(self.expr().json_contains(value).unchecked())
    }

    /// Returns the number of elements in this JSON array column, as [`Expr::json_length`].
    #[must_use]
    pub fn json_length(self) -> Typed<Option<i64>, OfColumn<M, C>> {
        self.expr().json_length()
    }
}

/// A vector column type, supporting [`Column::cosine_distance`].
#[doc(hidden)]
pub trait __Vector {}

impl __Vector for Vector {}
impl<T: __Vector> __Vector for Option<T> {}

impl<M, T: __Vector, C> Column<M, T, C> {
    /// Returns the cosine distance between this vector column and `embedding`, as
    /// [`Expr::cosine_distance`].
    #[must_use]
    pub fn cosine_distance(self, embedding: &[f32]) -> Typed<Option<f64>, OfColumn<M, C>> {
        self.expr().cosine_distance(embedding)
    }
}

impl<M, T: ColumnType<Kind = Num>, C> Operand<T::Base> for Column<M, T, C> {
    type Null = T::Null;
    type Facts = OfColumn<M, C>;

    fn __operand(self) -> Expr {
        self.untyped()
    }
}

macro_rules! column_arithmetic {
    ($($trait:ident $method:ident),*) => { $(
        impl<M, T, C, R> std::ops::$trait<R> for Column<M, T, C>
        where
            T: ColumnType<Kind = Num>,
            Typed<T, OfColumn<M, C>>: std::ops::$trait<R>,
        {
            type Output = <Typed<T, OfColumn<M, C>> as std::ops::$trait<R>>::Output;

            fn $method(self, rhs: R) -> Self::Output {
                std::ops::$trait::$method(self.expr(), rhs)
            }
        }
    )* };
}

column_arithmetic!(Add add, Sub sub, Mul mul, Rem rem);

impl<M, T, C> IntoExpr for Column<M, T, C> {
    fn into_expr(self) -> Expr {
        self.untyped()
    }
}

impl<M, T, C> IntoColumn for Column<M, T, C> {
    fn into_column(self) -> Expr {
        self.untyped()
    }
}

impl<M, T, C, V: ComparableTo<T>> InOrderOfColumn<V> for Column<M, T, C> {
    fn __into_column(self) -> Expr {
        self.untyped()
    }
}

/// A type whose columns a query of model `M` can name.
///
/// The type is either `M` itself or a [`JoinRow`](super::JoinRow), whose table a relation's query
/// joins.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a column of `{Self}` isn't a column of a `{M}` query",
    label = "expected a column of `{M}`, or of a join row",
    note = "pass a column of the query's model, or of the join row of the relation whose related models it queries"
)]
pub trait QueryTable<M> {}

impl<M: Model> QueryTable<M> for M {}

impl<M: Model, Q: QueryTable<M>, T: Decode, C> OrderColumn<M> for Column<Q, T, C> {
    fn __order(self, direction: Direction) -> Order {
        self.order(direction).unchecked()
    }
}

impl<M, T, C> From<Column<M, T, C>> for Expr {
    fn from(column: Column<M, T, C>) -> Self {
        column.untyped()
    }
}

impl<M, T: Decode, C> From<Column<M, T, C>> for Order {
    fn from(column: Column<M, T, C>) -> Self {
        column.asc().unchecked()
    }
}

impl<M, T, C> From<Column<M, T, C>> for Selection {
    fn from(column: Column<M, T, C>) -> Self {
        column.untyped().into()
    }
}

/// A value that a column of type `T` can be compared with.
///
/// Every column compares with a `T`, a reference to a `T`, another column of type `T`, or a
/// `db::table` query that selects one column. A
/// column of `Option<T>` also compares with a `T` and with `None`. Text columns accept `&str`,
/// integer columns accept any integer type, and `Timestamp` columns accept a `ZonedDateTime`,
/// such as `laravel::now()`.
#[diagnostic::on_unimplemented(
    message = "a `{T}` column can't be compared with `{Self}`",
    label = "expected a value of the column's type",
    note = "compare a column with a value of its own type, or use `col(..)` for an untyped comparison"
)]
pub trait ComparableTo<T>: IntoExpr {
    /// What the value reads, which is nothing unless it is a column, an expression, or a subquery.
    type Facts: Facts;

    /// Returns the value as the column's type, when it has that type. A find-or-create's create
    /// reads it.
    #[doc(hidden)]
    fn __typed(&self) -> Option<T> {
        None
    }
}

// `Decode` holds for every column type and not for `Builder`, which lets a subquery compare with
// every column.
impl<T: IntoExpr + Clone + Decode> ComparableTo<T> for T {
    type Facts = Lit;

    fn __typed(&self) -> Option<T> {
        Some(self.clone())
    }
}

impl<'a, T: Clone> ComparableTo<T> for &'a T
where
    &'a T: IntoExpr,
{
    type Facts = Lit;

    fn __typed(&self) -> Option<T> {
        Some((*self).clone())
    }
}

impl<T: IntoExpr + Clone + Decode> ComparableTo<Option<T>> for T {
    type Facts = Lit;

    fn __typed(&self) -> Option<Option<T>> {
        Some(Some(self.clone()))
    }
}

impl<'a, T: Clone> ComparableTo<Option<T>> for &'a T
where
    &'a T: IntoExpr,
{
    type Facts = Lit;

    fn __typed(&self) -> Option<Option<T>> {
        Some(Some((*self).clone()))
    }
}

impl ComparableTo<String> for &str {
    type Facts = Lit;

    fn __typed(&self) -> Option<String> {
        Some((*self).to_owned())
    }
}

/// A date or a time of day written as text, such as `"2025-01-10"`, which the database reads.
macro_rules! written {
    ($($type:ty),*) => { $(
        impl ComparableTo<$type> for &str {
            type Facts = Lit;
        }

        impl ComparableTo<Option<$type>> for &str {
            type Facts = Lit;
        }
    )* };
}

written!(civil::Date, civil::Time);

impl ComparableTo<Option<String>> for &str {
    type Facts = Lit;

    fn __typed(&self) -> Option<Option<String>> {
        Some(Some((*self).to_owned()))
    }
}

/// What a column's [`is_in`](Column::is_in) accepts: a list of values that the column can be
/// [compared with](ComparableTo), or a `db::table` query that selects one column.
#[diagnostic::on_unimplemented(
    message = "a `{T}` column's `is_in` can't take `{Self}`",
    label = "expected a list of values of the column's type, or a `db::table` query",
    note = "pass an array, a `Vec`, or another iterator of the column's values, or a `db::table` query that selects one column"
)]
pub trait ComparableList<T> {
    /// What the list reads, which is nothing unless it is a subquery.
    type Facts: Facts;

    #[doc(hidden)]
    fn __in(self, column: Expr) -> Condition;
}

impl<T, I: IntoIterator<Item: ComparableTo<T, Facts = Lit>>> ComparableList<T> for I {
    type Facts = Lit;

    fn __in(self, column: Expr) -> Condition {
        let values: Vec<Expr> = self.into_iter().map(IntoExpr::into_expr).collect();
        column.is_in(values)
    }
}

impl<T> ComparableList<T> for Builder {
    type Facts = Lit;

    fn __in(self, column: Expr) -> Condition {
        column.is_in(self)
    }
}

/// Lets a `ZonedDateTime`, such as `laravel::now()`, compare with a `Timestamp` column as an
/// instant.
macro_rules! comparable_zoned {
    ($($zoned:ty),*) => { $(
        impl ComparableTo<Timestamp> for $zoned {
    type Facts = Lit;

            fn __typed(&self) -> Option<Timestamp> {
                Some(self.timestamp())
            }
        }

        impl ComparableTo<Option<Timestamp>> for $zoned {
    type Facts = Lit;

            fn __typed(&self) -> Option<Option<Timestamp>> {
                Some(Some(self.timestamp()))
            }
        }
    )* };
}

comparable_zoned!(ZonedDateTime, &ZonedDateTime);

impl<N, T, C> ComparableTo<T> for Column<N, T, C> {
    type Facts = OfColumn<N, C>;
}

/// A `db::table` query that selects one column, as a subquery. The database, not the compiler,
/// checks the column's type.
impl<T> ComparableTo<T> for Builder {
    type Facts = Lit;
}

impl<N, T, C> ComparableTo<Option<T>> for Column<N, T, C> {
    type Facts = OfColumn<N, C>;
}

impl<N, T, C> ComparableTo<T> for Column<N, Option<T>, C> {
    type Facts = OfColumn<N, C>;
}

macro_rules! comparable_integers {
    ($($column:ty: $($value:ty),*;)*) => { $( $(
        impl ComparableTo<$column> for $value {
    type Facts = Lit;

            fn __typed(&self) -> Option<$column> {
                <$column>::try_from(*self).ok()
            }
        }
        impl ComparableTo<Option<$column>> for $value {
    type Facts = Lit;

            fn __typed(&self) -> Option<Option<$column>> {
                <$column>::try_from(*self).ok().map(Some)
            }
        }
    )* )* };
}

comparable_integers! {
    i16: i8, i32, i64, u8, u16, u32, u64;
    i32: i8, i16, i64, u8, u16, u32, u64;
    i64: i8, i16, i32, u8, u16, u32, u64;
    u16: i8, i16, i32, i64, u8, u32, u64;
    u32: i8, i16, i32, i64, u8, u16, u64;
    u64: i8, i16, i32, i64, u8, u16, u32;
}

impl ComparableTo<f32> for f64 {
    type Facts = Lit;
}
impl ComparableTo<Option<f32>> for f64 {
    type Facts = Lit;
}
impl ComparableTo<f64> for f32 {
    type Facts = Lit;

    fn __typed(&self) -> Option<f64> {
        Some(f64::from(*self))
    }
}
impl ComparableTo<Option<f64>> for f32 {
    type Facts = Lit;

    fn __typed(&self) -> Option<Option<f64>> {
        Some(Some(f64::from(*self)))
    }
}
