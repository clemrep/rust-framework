//! What a typed query knows about itself at compile time.
//!
//! A typed expression carries three facts: the tables it reads, the columns it reads outside an
//! aggregate, and whether it holds an aggregate. A query carries the tables it may read. Each
//! clause compares the two, so a query that the database would refuse doesn't compile.
//!
//! The facts are type-level lists. They cost nothing when a query runs, because an expression is
//! the same untyped tree either way.

use std::fmt;
use std::marker::PhantomData;

macro_rules! markers {
    ($($(#[$doc:meta])* $name:ident $(<$($param:ident),+>)?;)*) => { $(
        $(#[$doc])*
        pub struct $name $(<$($param),+>(PhantomData<fn() -> ($($param,)+)>))?;

        impl $(<$($param),+>)? fmt::Debug for $name $(<$($param),+>)? {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(stringify!($name))
            }
        }
    )* };
}

markers! {
    /// The empty list.
    Nil;
    /// A list of types: `H`, then the list `T`.
    Cons<H, T>;
    /// A table that a `left_join` brought in, so what a query reads from it may be NULL.
    Nullable<T>;
    /// The end of a subquery's own tables. The tables after it belong to the query around it.
    Outer<S>;
    /// Every column of the table `M`, which is what grouping by the table's key makes readable.
    RowOf<M>;
    /// The column `C` of the table `M`.
    Col<M, C>;
    /// A column that `#[model]` gave no type of its own, such as a column of an embedded value.
    Unnamed;
    /// The column `C` of a model, read under an alias of the model.
    Aliased<C>;
    /// What a subquery reads from the query around it: columns the outer query can't name.
    Opaque;
    /// The mode of a query that has no `group_by`.
    Ungrouped;
    /// The mode of a query grouped by the list `GL`.
    Grouped<GL>;
    /// The selection of a model query that returns the models `M`.
    Whole<M>;
    /// The selection of a query whose rows are `Out`, which reads the columns `B` outside an
    /// aggregate and holds an aggregate when `A` is [`Yes`].
    Sel<Out, B, A>;
    /// The selection of a query that selects before it returns rows. A `right_join` on a model's
    /// query leaves the query's own model out of some rows, and a query of an alias reads the model
    /// under another name, so neither returns models.
    Unselected;
    /// The facts of an expression: the tables `N` it reads, the columns `B` it reads outside an
    /// aggregate, and whether it holds an aggregate (`A` is [`Yes`] or [`No`]).
    Fx<N, B, A>;
    /// Where the compiler found a table: first in the list.
    Here;
    /// Where the compiler found a table: first in the list, through a `left_join`.
    HereNullable;
    /// Where the compiler found a table: in the rest of the list, at `I`.
    There<I>;
    /// Where the compiler found a table: in the query around a subquery, at `I`.
    Beyond<I>;
    /// Where the compiler found a join row's table: in the join that a relation's query makes.
    AnyJoinRow;
    /// How the compiler found a column grouped: the `group_by` names it, at `I`.
    Direct<I>;
    /// How the compiler found a column grouped: the `group_by` names its table's key, at `I`.
    ByKey<I>;
    /// The type-level `true`.
    Yes;
    /// The type-level `false`.
    No;
}

/// A type that `#[model]` names a column with, which lets a query group by that column.
#[doc(hidden)]
pub trait ColumnMarker: Send + Sync + 'static {}

impl ColumnMarker for Unnamed {}

/// The list of the tables `$table`, such as `Tables![Post, User]`.
#[macro_export]
#[doc(hidden)]
macro_rules! __db_tables {
    () => { $crate::db::typed::Nil };
    ($head:ty $(, $rest:ty)* $(,)?) => { $crate::db::typed::Cons<$head, $crate::__db_tables![$($rest),*]> };
}

/// A type-level boolean: [`Yes`] or [`No`].
pub trait Bool {
    /// `Self` or `B`.
    type Or<B: Bool>: Bool;
    /// The type of a `T` value read where `Self` says whether it may be NULL.
    type Wrap<T>;
    /// `Y` when `Self` is [`Yes`], and `N` when it is [`No`].
    type Pick<Y, N>;
}

impl Bool for Yes {
    type Or<B: Bool> = Yes;
    type Wrap<T> = Option<T>;
    type Pick<Y, N> = Y;
}

impl Bool for No {
    type Or<B: Bool> = B;
    type Wrap<T> = T;
    type Pick<Y, N> = N;
}

/// The scope `Self` holds the table `T`: the query reads from it or joins it.
///
/// The compiler infers `I`, which is where the table is in the scope.
#[diagnostic::on_unimplemented(
    message = "the table of `{T}` isn't in this query",
    label = "this reads `{T}`, which the query neither reads from nor joins",
    note = "join the table first, or read it in a subquery, such as `has_where` or `exists`"
)]
pub trait Has<T, I> {
    /// Whether the table came through a `left_join`.
    type Null: Bool;
}

impl<T, Tl> Has<T, Here> for Cons<T, Tl> {
    type Null = No;
}

impl<T, Tl> Has<T, HereNullable> for Cons<Nullable<T>, Tl> {
    type Null = Yes;
}

impl<T, H, Tl: Has<T, I>, I> Has<T, There<I>> for Cons<H, Tl> {
    type Null = Tl::Null;
}

impl<T, S: Has<T, I>, I> Has<T, Beyond<I>> for Outer<S> {
    type Null = S::Null;
}

/// A relation's query joins its join row's table, whichever model it reads.
// A relation's query reads its join table, which no type of the query names, so the end of
// every list of tables holds every join row.
impl<J: JoinTable> Has<J, AnyJoinRow> for Nil {
    type Null = No;
}

/// A join row's table, which `#[join_row]` implements. A table that a query looks for and
/// doesn't read ends its search here, so the trait carries that error.
#[diagnostic::on_unimplemented(
    message = "the table of `{Self}` isn't in this query",
    label = "this reads `{Self}`, which the query neither reads from nor joins",
    note = "join the model's query first, as in `.join({Self}::query(), ..)`, or read the table in a subquery, such as `has_where`"
)]
pub trait JoinTable {}

/// Every table of the list `Self` is in the scope `S`.
#[doc(hidden)]
pub trait Within<S, I> {
    /// Whether one of the tables came through a `left_join`.
    type Null: Bool;
}

impl<S> Within<S, Nil> for Nil {
    type Null = No;
}

impl<S: Has<H, I>, H, T: Within<S, Is>, I, Is> Within<S, Cons<I, Is>> for Cons<H, T> {
    type Null = <S::Null as Bool>::Or<T::Null>;
}

/// As [`Has`], but only among the query's own tables. An aggregate belongs to the query whose
/// tables it reads, so a subquery's aggregate can't read the query around it.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "an aggregate in a subquery can't read `{T}`, a table of the query around it",
    label = "this aggregates a table of the outer query",
    note = "the outer query would compute such an aggregate; read the outer table in `filter`, or outside the aggregate"
)]
pub trait OwnHas<T, I> {}

impl<T, Tl> OwnHas<T, Here> for Cons<T, Tl> {}
impl<T, Tl> OwnHas<T, HereNullable> for Cons<Nullable<T>, Tl> {}
impl<T, H, Tl: OwnHas<T, I>, I> OwnHas<T, There<I>> for Cons<H, Tl> {}
impl<J: JoinTable> OwnHas<J, AnyJoinRow> for Nil {}
impl<J: JoinTable, S> OwnHas<J, AnyJoinRow> for Outer<S> {}

#[doc(hidden)]
pub trait OwnWithin<S, I> {}

impl<S> OwnWithin<S, Nil> for Nil {}
impl<S: OwnHas<H, I>, H, T: OwnWithin<S, Is>, I, Is> OwnWithin<S, Cons<I, Is>> for Cons<H, T> {}

/// The list `Self` holds the type `T`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{T}` is neither in the `group_by` nor inside an aggregate",
    label = "a grouped query reads this outside an aggregate",
    note = "add it to `group_by`, aggregate it, or group by its table's key. `RowOf<Post>` stands for any column of `Post`: a model query returns its models only when grouped by their key, and a column's own `eq` or `desc` reads the row, so write `Post::votes.expr().desc()` to name the one column"
)]
pub trait Contains<T, I> {}

impl<T, Tl> Contains<T, Here> for Cons<T, Tl> {}
impl<T, H, Tl: Contains<T, I>, I> Contains<T, There<I>> for Cons<H, Tl> {}

#[doc(hidden)]
pub trait Concat<R> {
    type Out: List;
}

impl<R: List> Concat<R> for Nil {
    type Out = R;
}

impl<H, T: Concat<R>, R> Concat<R> for Cons<H, T> {
    type Out = Cons<H, T::Out>;
}

/// The scope `Self` after a `right_join`, which may leave each of its tables out of a row.
#[doc(hidden)]
pub trait Nullify {
    type Out;
}

impl Nullify for Nil {
    type Out = Nil;
}

impl<S> Nullify for Outer<S> {
    type Out = Self;
}

impl<T: TableFacts, Tl: Nullify> Nullify for Cons<T, Tl> {
    type Out = Cons<Nullable<T>, Tl::Out>;
}

impl<T, Tl: Nullify> Nullify for Cons<Nullable<T>, Tl> {
    type Out = Cons<Nullable<T>, Tl::Out>;
}

/// What a column of the model `M` groups by, read under the name `A`.
#[doc(hidden)]
pub trait Renamed<A> {
    type Out;
}

impl<M, C, A> Renamed<A> for Col<M, C> {
    type Out = Col<A, Aliased<C>>;
}

impl<M, A> Renamed<A> for RowOf<M> {
    type Out = RowOf<A>;
}

/// A scope without its [`Outer`] boundaries.
#[doc(hidden)]
pub trait Flatten {
    type Flat: List;
}

impl Flatten for Nil {
    type Flat = Nil;
}

impl<H, T: Flatten> Flatten for Cons<H, T> {
    type Flat = Cons<H, T::Flat>;
}

impl<S: Flatten> Flatten for Outer<S> {
    type Flat = S::Flat;
}

/// What a query needs from the query around it, once it is a subquery.
#[doc(hidden)]
pub trait ScopeTail {
    /// The outer tables it may read. A query that stands alone reads none.
    type Free: List;
    /// The outer columns it reads, which the outer query can't name.
    type FreeBare: List;
}

impl ScopeTail for Nil {
    type Free = Nil;
    type FreeBare = Nil;
}

impl<H, T: ScopeTail> ScopeTail for Cons<H, T> {
    type Free = T::Free;
    type FreeBare = T::FreeBare;
}

impl<S: Flatten> ScopeTail for Outer<S> {
    type Free = S::Flat;
    type FreeBare = Cons<Opaque, Nil>;
}

/// The whole rows of a list of tables.
#[doc(hidden)]
pub trait Rows {
    type Out;
}

impl Rows for Nil {
    type Out = Nil;
}

impl<M, T: Rows> Rows for Cons<M, T> {
    type Out = Cons<RowOf<M>, T::Out>;
}

/// The tables of the query that `M::query()` starts: the model's own.
pub type Own<M> = Cons<M, Nil>;

/// The facts of a value that reads no table, such as a literal.
pub type Lit = Fx<Nil, Nil, No>;

/// The facts of an expression that may read any column of the tables `L` and holds no aggregate.
pub type Over<L> = Fx<L, <L as Rows>::Out, No>;

/// The facts of a column.
pub type OfColumn<M, C> = Fx<Cons<M, Nil>, Cons<Col<M, C>, Nil>, No>;

/// What an expression reads: [`Fx`] spells it out, and a model stands for "any column of this
/// model", so `Predicate<Post>` is a condition on posts.
pub trait Facts {
    /// The tables it reads.
    type Tables: List;
    /// The columns it reads outside an aggregate.
    type Bare: List;
    /// Whether it holds an aggregate.
    type Agg: Bool;
}

impl<N: List, B: List, A: Bool> Facts for Fx<N, B, A> {
    type Tables = N;
    type Bare = B;
    type Agg = A;
}

/// The tables of the query around a subquery, which [`correlated`](crate::db::Builder::correlated)
/// names: one model, or a tuple of up to three.
pub trait OuterTables {
    /// The tables, as a list.
    type Scope;
}

impl<T: TableFacts> OuterTables for T {
    type Scope = Cons<T, Nil>;
}

impl<A: TableFacts, B: TableFacts> OuterTables for (A, B) {
    type Scope = Cons<A, Cons<B, Nil>>;
}

impl<A: TableFacts, B: TableFacts, C: TableFacts> OuterTables for (A, B, C) {
    type Scope = Cons<A, Cons<B, Cons<C, Nil>>>;
}

/// A model or a join row. As the facts of a condition, it stands for any of its columns, so
/// `Predicate<Post>` is a condition on `Post`. `#[model]` and `#[join_row]` implement it.
pub trait TableFacts: Sized + 'static {}

impl<T: TableFacts> Facts for T {
    type Tables = Cons<T, Nil>;
    type Bare = Cons<RowOf<T>, Nil>;
    type Agg = No;
}

impl<M1: TableFacts, M2: TableFacts> Facts for (M1, M2) {
    type Tables = Cons<M1, Cons<M2, Nil>>;
    type Bare = Cons<RowOf<M1>, Cons<RowOf<M2>, Nil>>;
    type Agg = No;
}

impl<M1: TableFacts, M2: TableFacts, M3: TableFacts> Facts for (M1, M2, M3) {
    type Tables = Cons<M1, Cons<M2, Cons<M3, Nil>>>;
    type Bare = Cons<RowOf<M1>, Cons<RowOf<M2>, Cons<RowOf<M3>, Nil>>>;
    type Agg = No;
}

/// A list of tables, which knows the facts of a condition that reads it: the model itself when
/// the list is one table and the condition holds no aggregate. Conditions on one model then share
/// a type, which lets a list or the arms of a `match` hold them.
#[doc(hidden)]
pub trait List {
    /// The facts of the list with `M` put before it.
    type AfterHead<M, B, A: Bool>;
    type Simple<B, A: Bool>;
}

impl List for Nil {
    type AfterHead<M, B, A: Bool> = A::Pick<Fx<Cons<M, Nil>, B, A>, M>;
    type Simple<B, A: Bool> = Fx<Nil, B, A>;
}

impl<H, T: List> List for Cons<H, T> {
    type AfterHead<M, B, A: Bool> = Fx<Cons<M, Cons<H, T>>, B, A>;
    type Simple<B, A: Bool> = T::AfterHead<H, B, A>;
}

#[doc(hidden)]
pub type Simple<F> = <<F as Facts>::Tables as List>::Simple<<F as Facts>::Bare, <F as Facts>::Agg>;

/// What `&` and `|` give for a condition on `Self` and a condition on `G`.
#[diagnostic::on_unimplemented(
    message = "`&` and `|` can't join a condition on `{Self}` with a condition on `{G}`",
    label = "these conditions read two different models",
    note = "join them with `.and(..)` or `.or(..)`, or pass each to its own `filter`"
)]
pub trait Both<G> {
    /// What the two conditions read together.
    type Out: Facts;
}

impl<T: TableFacts> Both<T> for T {
    type Out = T;
}

impl<T: TableFacts + Merge<Fx<N, B, A>>, N: List, B: List, A: Bool> Both<Fx<N, B, A>> for T {
    type Out = Merged<T, Fx<N, B, A>>;
}

impl<T: TableFacts, N: List, B: List, A: Bool> Both<T> for Fx<N, B, A>
where
    Self: Merge<T>,
{
    type Out = Merged<Self, T>;
}

impl<N: List, B: List, A: Bool, N2: List, B2: List, A2: Bool> Both<Fx<N2, B2, A2>> for Fx<N, B, A>
where
    Self: Merge<Fx<N2, B2, A2>>,
{
    type Out = Merged<Self, Fx<N2, B2, A2>>;
}

#[doc(hidden)]
pub trait Merge<R> {
    type Out: Facts;
}

impl<F: Facts, R: Facts> Merge<R> for F
where
    F::Tables: Concat<R::Tables>,
    F::Bare: Concat<R::Bare>,
{
    type Out =
        Fx<<F::Tables as Concat<R::Tables>>::Out, <F::Bare as Concat<R::Bare>>::Out, <F::Agg as Bool>::Or<R::Agg>>;
}

#[doc(hidden)]
pub type Merged<A, B> = <A as Merge<B>>::Out;

/// The facts of a comparison of a column of `M` with something of the facts `Self`.
///
/// Compared with a value, the comparison reads "any column of `M`", so `Post::votes.gt(100)` is a
/// `Predicate<Post>`, as every other comparison of a post's column with a value is. Such
/// conditions then fit one array, one `match`, or one function's return type.
#[doc(hidden)]
pub trait Against<M> {
    type Out;
}

impl<M> Against<M> for Fx<Nil, Nil, No> {
    type Out = M;
}

impl<M> Against<M> for Fx<Nil, Nil, Yes> {
    type Out = Fx<Cons<M, Nil>, Cons<RowOf<M>, Nil>, Yes>;
}

impl<M, H, T, A> Against<M> for Fx<Nil, Cons<H, T>, A> {
    type Out = Fx<Cons<M, Nil>, Cons<RowOf<M>, Cons<H, T>>, A>;
}

impl<M, H, T, B, A> Against<M> for Fx<Cons<H, T>, B, A> {
    type Out = Fx<Cons<M, Cons<H, T>>, Cons<RowOf<M>, B>, A>;
}

impl<M, P: TableFacts> Against<M> for P {
    type Out = Fx<Cons<M, Cons<P, Nil>>, Cons<RowOf<M>, Cons<RowOf<P>, Nil>>, No>;
}

/// The facts of an aggregate over an expression of the facts `F`.
#[doc(hidden)]
pub type Aggregated<F> = Fx<<F as Facts>::Tables, Nil, Yes>;

/// An expression with no aggregate, which is all that `filter` and a join's `on` take.
#[diagnostic::on_unimplemented(
    message = "an aggregate isn't allowed here",
    label = "this holds an aggregate, such as `count` or `sum`",
    note = "filter on an aggregate with `having` after `group_by`, and never aggregate an aggregate"
)]
pub trait NoAgg: Bool {}

impl NoAgg for No {}

/// Something an expression reads outside an aggregate: a column, a whole row, or an outer column.
#[doc(hidden)]
pub trait BareItem {
    type Tables;
}

impl<M> BareItem for RowOf<M> {
    type Tables = Cons<M, Nil>;
}

impl<M, C> BareItem for Col<M, C> {
    type Tables = Cons<M, Nil>;
}

impl BareItem for Opaque {
    type Tables = Nil;
}

/// Whether one of the columns `Self` comes through a `left_join` of the scope `S`.
#[doc(hidden)]
pub trait BareNull<S, I> {
    type Null: Bool;
}

impl<S> BareNull<S, Nil> for Nil {
    type Null = No;
}

impl<S, C: BareItem, T: BareNull<S, Is>, I, Is> BareNull<S, Cons<I, Is>> for Cons<C, T>
where
    C::Tables: Within<S, I>,
{
    type Null = <<C::Tables as Within<S, I>>::Null as Bool>::Or<T::Null>;
}

/// An expression that holds an aggregate reads only the tables of the query it is used in.
#[doc(hidden)]
pub trait AggOwn<S, I> {}

impl<S, N, B> AggOwn<S, ()> for Fx<N, B, No> {}
impl<S, N: OwnWithin<S, I>, B, I> AggOwn<S, I> for Fx<N, B, Yes> {}

/// The `group_by` list `Self` lets a query read `C` outside an aggregate: the list holds `C`, or
/// it holds the key of the table of `C`.
#[diagnostic::on_unimplemented(
    message = "`{C}` is neither in the `group_by` nor inside an aggregate",
    label = "a grouped query reads this column outside an aggregate",
    note = "add it to `group_by`, aggregate it with a method such as `max` or `count`, or group by its table's key. `RowOf<Post>` stands for any column of `Post`: a column's own `eq` or `desc` reads it, so write `Post::votes.expr().desc()` to name the one column"
)]
pub trait Groups<C, I> {}

impl<GL: Contains<C, I>, C, I> Groups<C, Direct<I>> for GL {}
impl<GL: Contains<RowOf<M>, I>, M, C, I> Groups<Col<M, C>, ByKey<I>> for GL {}

#[doc(hidden)]
pub trait AllGrouped<GL, I> {}

impl<GL> AllGrouped<GL, Nil> for Nil {}
impl<GL: Groups<C, I>, C, T: AllGrouped<GL, Is>, I, Is> AllGrouped<GL, Cons<I, Is>> for Cons<C, T> {}

/// What grouping by a column makes readable: the column, or every column of its table when the
/// column is the table's key. `#[model]` implements it for the type that names each column.
#[doc(hidden)]
pub trait GroupName<M> {
    type Group;
}

/// Whether a selection agrees with a query's `group_by`.
#[diagnostic::on_unimplemented(
    message = "this query mixes aggregates with columns outside an aggregate and has no `group_by`",
    label = "the selection doesn't agree with the grouping",
    note = "add a `group_by` of the columns read outside an aggregate, or select only aggregates, or only columns"
)]
pub trait ValidIn<Mo, I> {
    /// Whether the query returns the one row of its aggregates, which an ordering can't apply to.
    const AGGREGATES: bool = false;
}

impl<M> ValidIn<Ungrouped, ()> for Whole<M> {}
impl ValidIn<Ungrouped, ()> for Unselected {}
impl<M, GL: Groups<RowOf<M>, I>, I> ValidIn<Grouped<GL>, I> for Whole<M> {}
impl<Out, B> ValidIn<Ungrouped, ()> for Sel<Out, B, No> {}

impl<Out> ValidIn<Ungrouped, ()> for Sel<Out, Nil, Yes> {
    const AGGREGATES: bool = true;
}

impl<Out, B: AllGrouped<GL, I>, A, GL, I> ValidIn<Grouped<GL>, I> for Sel<Out, B, A> {}
