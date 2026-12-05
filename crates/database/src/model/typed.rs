//! Typed expressions, which a model's columns build and which a model query checks.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use super::{__Date, __Json, __Text, __Time, __Vector, ComparableList, ComparableTo, Numeric, Ordered};
use crate::db::typed::{
    Aggregated, Bool, Both, Facts, Fx, Lit, Merge, Merged, Nil, No, NoAgg, Rows, Simple, Within, Yes,
};
use crate::db::{
    Arithmetic, Combine, Condition, Decode, Direction, Expr, ExprKind, IntoColumn, IntoCondition, IntoExpr, Json,
    JsonElement, Order, Raw, Search, Value, Vector, col,
};
use crate::time::{Timestamp, ZonedDateTime, civil};

/// How a column's type compares and computes in SQL.
///
/// Every type that the framework stores in a column implements it, and so do the types that derive
/// `Enum` or `Newtype`. Implement it for a type whose [`Decode`] you write yourself, so that a
/// typed query can select the column and compare it with a subquery.
pub trait ColumnType {
    /// The family of types it compares with: [`Num`] for every number, [`Text`] for text, and the
    /// type itself otherwise.
    type Kind;
    /// The type without its `Option`.
    type Base;
    /// Whether it is an `Option`.
    type Null: Bool;
}

/// The [`ColumnType::Kind`] of every number.
#[derive(Debug)]
pub struct Num;

/// The [`ColumnType::Kind`] of text.
#[derive(Debug)]
pub struct Text;

macro_rules! column_types {
    ($($type:ty => $kind:ty),* $(,)?) => { $(
        impl ColumnType for $type {
            type Kind = $kind;
            type Base = $type;
            type Null = No;
        }
    )* };
}

column_types!(
    i8 => Num, i16 => Num, i32 => Num, i64 => Num, u8 => Num, u16 => Num, u32 => Num, u64 => Num, usize => Num,
    f32 => Num, f64 => Num, crate::numeric::Decimal => Num, String => Text, bool => bool, Vec<u8> => Vec<u8>,
    std::net::IpAddr => std::net::IpAddr, std::net::Ipv4Addr => std::net::IpAddr,
    std::net::Ipv6Addr => std::net::IpAddr, serde_json::Value => serde_json::Value,
    serde_json::Map<String, serde_json::Value> => serde_json::Value, uuid::Uuid => uuid::Uuid,
    ulid::Ulid => ulid::Ulid, Vector => Vector, civil::Date => civil::Date, civil::Time => civil::Time,
    civil::DateTime => civil::DateTime, Timestamp => Timestamp, ZonedDateTime => Timestamp,
);

impl<T> ColumnType for Json<T> {
    type Kind = serde_json::Value;
    type Base = Self;
    type Null = No;
}

impl<T: JsonElement> ColumnType for Vec<T> {
    type Kind = serde_json::Value;
    type Base = Self;
    type Null = No;
}

impl<T: ColumnType> ColumnType for Option<T> {
    type Kind = T::Kind;
    type Base = T::Base;
    type Null = Yes;
}

/// The type of a value computed from a `T` that is NULL whenever the `T` is.
#[doc(hidden)]
pub type Like<T, V> = <<T as ColumnType>::Null as Bool>::Wrap<V>;

/// The facts of a condition that compares `F` with `L` and `H`.
type Between<F, L, H> = Simple<Merged<Merged<F, L>, H>>;

/// A value of a JSON document, which [`Column::path`](crate::model::Column::path) reads.
#[derive(Debug)]
pub struct JsonValue;

impl ColumnType for JsonValue {
    type Kind = serde_json::Value;
    type Base = Self;
    type Null = Yes;
}

/// An expression whose value has the type `T` and which reads what `F` says.
///
/// A model's column builds one, as `Post::votes.sum()` or `Post::votes + 1` do. A model query
/// takes it wherever it takes a column, and refuses it when it reads a table that the query
/// doesn't.
pub struct Typed<T, F> {
    pub(crate) expr: Expr,
    marker: PhantomData<fn() -> (T, F)>,
}

/// A condition that reads what `F` says, such as `Post::votes.gt(100)`.
///
/// `F` may be a model, which stands for any of its columns, so a scope returns `Predicate<Post>`:
///
/// ```no_run
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub votes: i64 }
/// use laravel::db::Predicate;
///
/// impl Post {
///     pub fn popular() -> Predicate<Post> {
///         Post::votes.gt(100).scoped()
///     }
/// }
/// ```
pub struct Predicate<F> {
    pub(crate) condition: Condition,
    marker: PhantomData<fn() -> F>,
}

/// An ordering that reads what `F` says, such as `Post::votes.desc()`.
pub struct OrderBy<F> {
    pub(crate) order: Order,
    marker: PhantomData<fn() -> F>,
}

impl<T, F> Clone for Typed<T, F> {
    fn clone(&self) -> Self {
        Self::new(self.expr.clone())
    }
}

impl<F> Clone for Predicate<F> {
    fn clone(&self) -> Self {
        Self::new(self.condition.clone())
    }
}

impl<F> Clone for OrderBy<F> {
    fn clone(&self) -> Self {
        Self::new(self.order.clone())
    }
}

impl<T, F> fmt::Debug for Typed<T, F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.expr.fmt(formatter)
    }
}

impl<F> fmt::Debug for Predicate<F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.condition.fmt(formatter)
    }
}

impl<F> fmt::Debug for OrderBy<F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.order.fmt(formatter)
    }
}

impl<F> Predicate<F> {
    pub(crate) const fn new(condition: Condition) -> Self {
        Self {
            condition,
            marker: PhantomData,
        }
    }

    /// Returns the condition without what it reads, which a query then no longer checks.
    #[must_use]
    pub fn unchecked(self) -> Condition {
        self.condition
    }
}

impl<F: Facts> Predicate<F> {
    /// Matches rows that meet both conditions. Unlike `&`, it joins conditions on two different
    /// models.
    #[must_use]
    pub fn and<G: Facts>(self, other: Predicate<G>) -> Predicate<Merged<F, G>>
    where
        F: Merge<G>,
    {
        Predicate::new(self.condition & other.condition)
    }

    /// Matches rows that meet either condition. Unlike `|`, it joins conditions on two different
    /// models.
    #[must_use]
    pub fn or<G: Facts>(self, other: Predicate<G>) -> Predicate<Merged<F, G>>
    where
        F: Merge<G>,
    {
        Predicate::new(self.condition | other.condition)
    }

    /// Returns the condition as one that reads the tables of `P`, such as a model.
    ///
    /// A condition's type spells out each column it reads. Call `scoped` to return a condition from
    /// a function, where `Predicate<Post>` is the type to write.
    #[must_use]
    pub fn scoped<P, I>(self) -> Predicate<P>
    where
        P: Facts<Agg = No>,
        P::Tables: Rows<Out = P::Bare>,
        F::Tables: Within<P::Tables, I>,
        F::Agg: NoAgg,
    {
        Predicate::new(self.condition)
    }
}

impl<F> OrderBy<F> {
    pub(crate) const fn new(order: Order) -> Self {
        Self {
            order,
            marker: PhantomData,
        }
    }

    /// Returns the ordering without what it reads, which a query then no longer checks.
    #[must_use]
    pub fn unchecked(self) -> Order {
        self.order
    }
}

impl<T, F> Typed<T, F> {
    pub(crate) const fn new(expr: Expr) -> Self {
        Self {
            expr,
            marker: PhantomData,
        }
    }

    /// Returns the expression without its type and what it reads, which a query then no longer
    /// checks.
    #[must_use]
    pub fn unchecked(self) -> Expr {
        self.expr
    }

    /// Returns the expression as one of another type, for arithmetic with a number of that type.
    /// The SQL is unchanged, and the compiler takes your word that the database returns a `U`, or
    /// NULL when the expression may be NULL, which reads as an `Option<U>`.
    ///
    /// Arithmetic combines numbers of one type, so this is how a price multiplies a quantity:
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # #[model] pub struct Line { pub id: i64, pub price: f64, pub quantity: i32 }
    /// let totals = Line::query().select(Line::price * Line::quantity.read_as::<f64>());
    /// ```
    #[must_use]
    pub fn read_as<U: ColumnType>(self) -> Typed<Like<T, U::Base>, F>
    where
        T: ColumnType,
    {
        Typed::new(self.expr)
    }

    /// Selects the expression under a name, in a `db::table` query.
    pub fn alias(self, alias: impl Into<String>) -> crate::db::Selection {
        self.expr.alias(alias)
    }

    fn compare<V: ComparableTo<T>>(
        self,
        value: V,
        compare: impl FnOnce(Expr, Expr) -> Condition,
    ) -> Predicate<Simple<Merged<F, V::Facts>>>
    where
        F: Merge<V::Facts>,
    {
        Predicate::new(compare(self.expr, value.into_expr()))
    }
}

impl<T, F: Facts> Typed<T, F> {
    /// Returns the expression as one that reads the tables of `P`, such as a model.
    #[must_use]
    pub fn scoped<P, I>(self) -> Typed<T, P>
    where
        P: Facts<Agg = No>,
        P::Tables: Rows<Out = P::Bare>,
        F::Tables: Within<P::Tables, I>,
        F::Agg: NoAgg,
    {
        Typed::new(self.expr)
    }

    /// Matches rows where the value equals `value`. On an `Option` type, `eq(None)` matches NULL.
    pub fn eq<V: ComparableTo<T>>(self, value: V) -> Predicate<Simple<Merged<F, V::Facts>>>
    where
        T: Send + Sync + 'static,
        F: Merge<V::Facts>,
    {
        let typed = value.__typed();
        let condition = self.expr.eq(value.into_expr());
        Predicate::new(match typed {
            Some(typed) => condition.typed(Arc::new(typed)),
            None => condition,
        })
    }

    /// Matches rows where the value doesn't equal `value`.
    pub fn ne<V: ComparableTo<T>>(self, value: V) -> Predicate<Simple<Merged<F, V::Facts>>>
    where
        F: Merge<V::Facts>,
    {
        self.compare(value, |left, right| left.ne(right))
    }

    /// Matches rows where the value differs from `value`, treating NULL as a value of its own.
    pub fn is_distinct_from<V: ComparableTo<T>>(self, value: V) -> Predicate<Simple<Merged<F, V::Facts>>>
    where
        F: Merge<V::Facts>,
    {
        self.compare(value, |left, right| left.is_distinct_from(right))
    }

    /// Matches rows where the value is less than `value`.
    pub fn lt<V: ComparableTo<T>>(self, value: V) -> Predicate<Simple<Merged<F, V::Facts>>>
    where
        F: Merge<V::Facts>,
    {
        self.compare(value, |left, right| left.lt(right))
    }

    /// Matches rows where the value is less than or equal to `value`.
    pub fn le<V: ComparableTo<T>>(self, value: V) -> Predicate<Simple<Merged<F, V::Facts>>>
    where
        F: Merge<V::Facts>,
    {
        self.compare(value, |left, right| left.le(right))
    }

    /// Matches rows where the value is greater than `value`.
    pub fn gt<V: ComparableTo<T>>(self, value: V) -> Predicate<Simple<Merged<F, V::Facts>>>
    where
        F: Merge<V::Facts>,
    {
        self.compare(value, |left, right| left.gt(right))
    }

    /// Matches rows where the value is greater than or equal to `value`.
    pub fn ge<V: ComparableTo<T>>(self, value: V) -> Predicate<Simple<Merged<F, V::Facts>>>
    where
        F: Merge<V::Facts>,
    {
        self.compare(value, |left, right| left.ge(right))
    }

    /// Matches rows where the value equals one of `values`, or one of the rows of a subquery.
    pub fn is_in<L: ComparableList<T>>(self, values: L) -> Predicate<Simple<Merged<F, L::Facts>>>
    where
        F: Merge<L::Facts>,
    {
        Predicate::new(values.__in(self.expr))
    }

    /// Matches rows where the value equals none of `values`, or none of the rows of a subquery.
    pub fn is_not_in<L: ComparableList<T>>(self, values: L) -> Predicate<Simple<Merged<F, L::Facts>>>
    where
        F: Merge<L::Facts>,
    {
        Predicate::new(!values.__in(self.expr))
    }

    /// Matches rows where the value is between `low` and `high`, including both ends.
    pub fn between<L: ComparableTo<T>, H: ComparableTo<T>>(
        self,
        low: L,
        high: H,
    ) -> Predicate<Between<F, L::Facts, H::Facts>>
    where
        F: Merge<L::Facts>,
        Merged<F, L::Facts>: Merge<H::Facts>,
    {
        Predicate::new(self.expr.between(low.into_expr(), high.into_expr()))
    }

    /// Orders by this value, smallest first.
    pub fn asc(self) -> OrderBy<F>
    where
        T: Decode,
    {
        self.order(Direction::Asc)
    }

    /// Orders by this value, largest first.
    pub fn desc(self) -> OrderBy<F>
    where
        T: Decode,
    {
        self.order(Direction::Desc)
    }

    /// Orders by this value in the given direction, such as one parsed from a request.
    pub fn order(self, direction: Direction) -> OrderBy<F>
    where
        T: Decode,
    {
        OrderBy::new(Order {
            nullable: T::NULLABLE,
            ..self.expr.order(direction)
        })
    }
}

/// Aggregates. An aggregate of an aggregate doesn't compile.
impl<T, F: Facts<Agg: NoAgg>> Typed<T, F> {
    /// Counts the rows where this value isn't NULL (`COUNT(value)`).
    #[must_use]
    pub fn count(self) -> Typed<u64, Aggregated<F>> {
        Typed::new(self.expr.count())
    }

    /// Counts the distinct values that aren't NULL (`COUNT(DISTINCT value)`).
    #[must_use]
    pub fn count_distinct(self) -> Typed<u64, Aggregated<F>> {
        Typed::new(self.expr.count_distinct())
    }

    /// Sums the values (`SUM(value)`), which is NULL over no rows.
    #[must_use]
    pub fn sum(self) -> Typed<Option<T::Sum>, Aggregated<F>>
    where
        T: Numeric,
    {
        Typed::new(self.expr.sum())
    }

    /// Averages the values (`AVG(value)`), which is NULL over no rows.
    #[must_use]
    pub fn avg(self) -> Typed<Option<f64>, Aggregated<F>>
    where
        T: Numeric,
    {
        Typed::new(self.expr.avg())
    }

    /// Returns the smallest value (`MIN(value)`), which is NULL over no rows.
    #[must_use]
    pub fn min(self) -> Typed<Option<T::Value>, Aggregated<F>>
    where
        T: Ordered,
    {
        Typed::new(self.expr.min())
    }

    /// Returns the largest value (`MAX(value)`), which is NULL over no rows.
    #[must_use]
    pub fn max(self) -> Typed<Option<T::Value>, Aggregated<F>>
    where
        T: Ordered,
    {
        Typed::new(self.expr.max())
    }
}

impl<T, F: Facts> Typed<Option<T>, F> {
    /// Matches rows where the value is NULL.
    #[must_use]
    pub fn is_null(self) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.is_null())
    }

    /// Matches rows where the value isn't NULL.
    #[must_use]
    pub fn is_not_null(self) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.is_not_null())
    }
}

impl<T, F: Facts> Typed<T, F>
where
    ZonedDateTime: ComparableTo<T>,
{
    /// Matches rows where the value is earlier than now, as [`Expr::is_past`].
    #[track_caller]
    #[must_use]
    pub fn is_past(self) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.is_past())
    }

    /// Matches rows where the value is later than now, as [`Expr::is_future`].
    #[track_caller]
    #[must_use]
    pub fn is_future(self) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.is_future())
    }

    /// Matches rows where the value falls on today's date in UTC, as [`Expr::is_today`].
    #[track_caller]
    #[must_use]
    pub fn is_today(self) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.is_today())
    }

    /// Matches rows where the value falls on a date before today in UTC.
    #[track_caller]
    #[must_use]
    pub fn is_before_today(self) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.is_before_today())
    }

    /// Matches rows where the value falls on a date after today in UTC.
    #[track_caller]
    #[must_use]
    pub fn is_after_today(self) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.is_after_today())
    }
}

impl<T: __Text, F: Facts> Typed<T, F> {
    /// Matches rows where the value matches `pattern`, as [`Expr::like`].
    pub fn like(self, pattern: impl AsRef<str>) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.like(pattern.as_ref().to_owned()))
    }

    /// Matches rows where the value matches `pattern`, as [`Expr::like_case_sensitive`].
    pub fn like_case_sensitive(self, pattern: impl AsRef<str>) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.like_case_sensitive(pattern.as_ref().to_owned()))
    }

    /// Matches rows where the value starts with `text`.
    pub fn starts_with(self, text: impl AsRef<str>) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.like_text("", text.as_ref(), "%"))
    }

    /// Matches rows where the value ends with `text`.
    pub fn ends_with(self, text: impl AsRef<str>) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.like_text("%", text.as_ref(), ""))
    }

    /// Matches rows where the value contains `text`.
    pub fn contains(self, text: impl AsRef<str>) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.like_text("%", text.as_ref(), "%"))
    }
}

impl<T: __Date + ColumnType, F> Typed<T, F> {
    /// Returns the date part of this value, as [`Expr::date`].
    #[must_use]
    pub fn date(self) -> Typed<Like<T, civil::Date>, F> {
        Typed::new(self.expr.date())
    }

    /// Returns the year of this value, as [`Expr::year`].
    #[must_use]
    pub fn year(self) -> Typed<Like<T, i64>, F> {
        Typed::new(self.expr.year())
    }

    /// Returns the month of this value from 1 to 12, as [`Expr::month`].
    #[must_use]
    pub fn month(self) -> Typed<Like<T, i64>, F> {
        Typed::new(self.expr.month())
    }

    /// Returns the day of the month of this value from 1 to 31, as [`Expr::day`].
    #[must_use]
    pub fn day(self) -> Typed<Like<T, i64>, F> {
        Typed::new(self.expr.day())
    }
}

impl<T: __Time + ColumnType, F> Typed<T, F> {
    /// Returns the time part of this value, as [`Expr::time`].
    #[must_use]
    pub fn time(self) -> Typed<Like<T, civil::Time>, F> {
        Typed::new(self.expr.time())
    }
}

impl<T: __Json, F: Facts> Typed<T, F> {
    /// Matches rows where this JSON value contains `value`, as [`Expr::json_contains`].
    pub fn json_contains<'a>(self, value: impl Into<Value<'a>>) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.json_contains(value))
    }

    /// Returns the number of elements in this JSON array, as [`Expr::json_length`].
    #[must_use]
    pub fn json_length(self) -> Typed<Option<i64>, F> {
        Typed::new(self.expr.json_length())
    }
}

impl<F: Facts> Typed<JsonValue, F> {
    /// Matches rows where this JSON value is NULL or missing.
    #[must_use]
    pub fn is_null(self) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.is_null())
    }

    /// Matches rows where this JSON value is present.
    #[must_use]
    pub fn is_not_null(self) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.is_not_null())
    }

    /// Matches rows where the document has this path, as [`Expr::json_has_key`].
    #[must_use]
    pub fn json_has_key(self) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.json_has_key())
    }

    /// Matches rows where this JSON value contains `value`, as [`Expr::json_contains`].
    pub fn json_contains<'a>(self, value: impl Into<Value<'a>>) -> Predicate<Simple<F>> {
        Predicate::new(self.expr.json_contains(value))
    }

    /// Returns the number of elements in this JSON array, as [`Expr::json_length`].
    #[must_use]
    pub fn json_length(self) -> Typed<Option<i64>, F> {
        Typed::new(self.expr.json_length())
    }
}

macro_rules! json_values {
    ($($value:ty),*) => { $(
        impl ComparableTo<JsonValue> for $value {
            type Facts = Lit;
        }
    )* };
}

json_values!(&str, String, bool, i32, i64, u32, u64, f64);

impl<T: __Vector, F> Typed<T, F> {
    /// Returns the cosine distance between this vector and `embedding`, as
    /// [`Expr::cosine_distance`].
    #[must_use]
    pub fn cosine_distance(self, embedding: &[f32]) -> Typed<Option<f64>, F> {
        Typed::new(self.expr.cosine_distance(embedding))
    }
}

/// A number in arithmetic with a typed expression: a column, another expression, or a value, of
/// the expression's type of number.
///
/// ```
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub votes: i64, pub score: f64 }
/// let more = Post::votes + 1;
/// let rest = Post::votes % 2;
/// let weighted = Post::votes.read_as::<f64>() * Post::score;
/// ```
///
/// A number of another type doesn't compile:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub votes: i64, pub score: f64 }
/// let more = Post::votes + 1.5;
/// ```
///
/// Nor does the remainder of a number that isn't whole:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub votes: i64, pub score: f64 }
/// let rest = Post::score % 2.0;
/// ```
///
/// A typed expression has no quotient, whose type differs from one database to the next. Divide
/// the untyped expressions that [`unchecked`](Typed::unchecked) returns, in a `db::table` query.
#[diagnostic::on_unimplemented(
    message = "`{Self}` isn't a `{B}`, the type of number this expression computes with",
    label = "expected a `{B}`, or a column or an expression of that type",
    note = "arithmetic combines numbers of one type: `read_as` gives an expression the type of the other"
)]
pub trait Operand<B> {
    /// Whether the operand may be NULL.
    type Null: Bool;
    /// What the operand reads.
    type Facts: Facts;
    #[doc(hidden)]
    fn __operand(self) -> Expr;
}

impl<T: ColumnType<Kind = Num>, F: Facts> Operand<T::Base> for Typed<T, F> {
    type Null = T::Null;
    type Facts = F;

    fn __operand(self) -> Expr {
        self.expr
    }
}

macro_rules! number_operands {
    ($($number:ty),*) => { $(
        impl Operand<$number> for $number {
            type Null = No;
            type Facts = Lit;

            fn __operand(self) -> Expr {
                self.into_expr()
            }
        }
    )* };
}

number_operands!(
    i8,
    i16,
    i32,
    i64,
    u8,
    u16,
    u32,
    u64,
    usize,
    f32,
    f64,
    crate::numeric::Decimal
);

/// The type of `T` computed with an operand: the type of `T`, as an `Option` when either may be
/// NULL, which `N` says of the operand.
#[doc(hidden)]
pub type Computed<T, N> = <<<T as ColumnType>::Null as Bool>::Or<N> as Bool>::Wrap<<T as ColumnType>::Base>;

/// A whole number, which has a remainder.
#[doc(hidden)]
pub trait Whole {}

macro_rules! whole_numbers {
    ($($number:ty),*) => { $( impl Whole for $number {} )* };
}

whole_numbers!(i8, i16, i32, i64, u8, u16, u32, u64, usize);

pub(crate) fn binary(left: Expr, operator: Arithmetic, right: Expr) -> Expr {
    Expr(ExprKind::Binary(Box::new(left), operator, Box::new(right)))
}

macro_rules! typed_arithmetic {
    ($($trait:ident $method:ident $operator:ident),*) => { $(
        impl<T, F, R> std::ops::$trait<R> for Typed<T, F>
        where
            T: ColumnType<Kind = Num>,
            F: Merge<R::Facts>,
            R: Operand<T::Base>,
        {
            type Output = Typed<Computed<T, R::Null>, Merged<F, R::Facts>>;

            fn $method(self, rhs: R) -> Self::Output {
                Typed::new(binary(self.expr, Arithmetic::$operator, rhs.__operand()))
            }
        }
    )* };
}

typed_arithmetic!(Add add Add, Sub sub Subtract, Mul mul Multiply);

// Databases disagree on the type of a quotient, so a typed expression has none. A remainder by
// zero is NULL on MySQL and SQLite, so it is an `Option`.
impl<T, F, R> std::ops::Rem<R> for Typed<T, F>
where
    T: ColumnType<Kind = Num, Base: Whole>,
    F: Merge<R::Facts>,
    R: Operand<T::Base>,
{
    type Output = Typed<Option<T::Base>, Merged<F, R::Facts>>;

    fn rem(self, rhs: R) -> Self::Output {
        Typed::new(binary(self.expr, Arithmetic::Remainder, rhs.__operand()))
    }
}

/// Counts the rows of a query or of each of its groups (`COUNT(*)`).
#[must_use]
pub fn count() -> Typed<u64, Fx<Nil, Nil, Yes>> {
    Typed::new(col("*").count())
}

/// A value as a typed expression that reads no table, such as `db::value(1_i64) + Post::votes`.
pub fn value<T: IntoExpr + Decode>(value: T) -> Typed<T, Lit> {
    Typed::new(value.into_expr())
}

impl<T, F> IntoExpr for Typed<T, F> {
    fn into_expr(self) -> Expr {
        self.expr
    }
}

impl<T, F> IntoColumn for Typed<T, F> {
    fn into_column(self) -> Expr {
        self.expr
    }
}

impl<T, F> From<Typed<T, F>> for crate::db::Selection {
    fn from(typed: Typed<T, F>) -> Self {
        typed.expr.into()
    }
}

/// An expression compares with a column of its kind of type: a number with any number, and an
/// `Option` with what it holds.
impl<T: ColumnType, U: ColumnType<Kind = T::Kind>, F: Facts> ComparableTo<T> for Typed<U, F> {
    type Facts = F;
}

impl<F> IntoCondition for Predicate<F> {
    fn into_condition(self) -> Option<Condition> {
        Some(self.condition)
    }
}

impl<F> IntoExpr for Predicate<F> {
    fn into_expr(self) -> Expr {
        self.condition.into_expr()
    }
}

impl<F> From<OrderBy<F>> for Order {
    fn from(ordering: OrderBy<F>) -> Self {
        ordering.order
    }
}

impl<F: Both<G>, G> std::ops::BitAnd<Predicate<G>> for Predicate<F> {
    type Output = Predicate<F::Out>;

    fn bitand(self, rhs: Predicate<G>) -> Self::Output {
        Predicate::new(self.condition & rhs.condition)
    }
}

impl<F: Both<G>, G> std::ops::BitOr<Predicate<G>> for Predicate<F> {
    type Output = Predicate<F::Out>;

    fn bitor(self, rhs: Predicate<G>) -> Self::Output {
        Predicate::new(self.condition | rhs.condition)
    }
}

impl<F> std::ops::Not for Predicate<F> {
    type Output = Self;

    fn not(self) -> Self {
        Self::new(!self.condition)
    }
}

/// An untyped condition joins a typed one without changing what the typed one reads, so the query
/// still checks the typed part.
macro_rules! untyped_operands {
    ($($untyped:ty),*) => { $(
        impl<F> std::ops::BitAnd<$untyped> for Predicate<F> {
            type Output = Self;

            fn bitand(self, rhs: $untyped) -> Self {
                Self::new(self.condition & Condition::from(rhs))
            }
        }

        impl<F> std::ops::BitOr<$untyped> for Predicate<F> {
            type Output = Self;

            fn bitor(self, rhs: $untyped) -> Self {
                Self::new(self.condition | Condition::from(rhs))
            }
        }

        impl<F> std::ops::BitAnd<Predicate<F>> for $untyped {
            type Output = Predicate<F>;

            fn bitand(self, rhs: Predicate<F>) -> Predicate<F> {
                Predicate::new(Condition::from(self) & rhs.condition)
            }
        }

        impl<F> std::ops::BitOr<Predicate<F>> for $untyped {
            type Output = Predicate<F>;

            fn bitor(self, rhs: Predicate<F>) -> Predicate<F> {
                Predicate::new(Condition::from(self) | rhs.condition)
            }
        }
    )* };
}

untyped_operands!(Condition, Raw, Search);

impl<F> Combine for Predicate<F> {
    type Combined = Self;

    fn __combined(condition: Condition) -> Self {
        Self::new(condition)
    }
}
