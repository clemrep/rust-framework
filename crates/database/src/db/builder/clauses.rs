//! What each clause of a query accepts.
//!
//! A [`db::table`](crate::db::table) query has no model, so its clauses take names and untyped
//! expressions and check nothing. A model query checks every typed argument against the tables it
//! reads. It still takes an untyped expression, such as `col(..)` or `db::raw!(..)`, which it
//! doesn't check.

use super::expr::exists_unchecked;
use super::facts::{Cons, Nil, Opaque};
use super::{Builder, Condition, Expr, IntoColumn, IntoCondition, Order, Raw, Search, Source};

/// A condition that [`filter`](Builder::filter) accepts on a query of `M` that reads the tables `S`.
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64, pub name: String }
/// # #[model] pub struct Post { pub id: i64, pub title: String }
/// let users = User::query().filter(Post::title.eq("Hello"));
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't filter this query",
    label = "expected a condition on the query's tables",
    note = "build one from a column of the query's model, such as `Post::votes.gt(100)`"
)]
pub trait Filter<M, S, I>: IntoCondition {}

impl<C: IntoCondition, S> Filter<(), S, ()> for C {}

/// A condition that [`having`](Builder::having) accepts.
///
/// A model query takes it after `group_by`, and it may read a grouped column or an aggregate.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't filter the groups of this query",
    label = "expected a condition on the grouped columns or on an aggregate, after `group_by`",
    note = "call `group_by` first, then pass a condition such as `Post::votes.sum().gt(100)`"
)]
pub trait Having<M, S, Mo, I>: IntoCondition {}

impl<C: IntoCondition, S, Mo> Having<(), S, Mo, ()> for C {}

/// An ordering that [`order_by`](Builder::order_by) accepts.
///
/// A model query without `group_by` orders by its tables' columns. After `group_by`, it orders by
/// a grouped column or by an aggregate.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't order this query",
    label = "expected an ordering on the query's tables",
    note = "pass a column of the query's model, such as `Post::created_at.desc()`. After `group_by`, order by a grouped column or by an aggregate"
)]
pub trait OrderIn<M, S, Mo, I> {
    #[doc(hidden)]
    fn __into_order(self) -> Order;
}

impl<O: Into<Order>, S, Mo> OrderIn<(), S, Mo, ()> for O {
    fn __into_order(self) -> Order {
        self.into()
    }
}

/// A table that a join adds to a query.
///
/// A model query that joins another model's query, such as `Post::query()`, may then read that
/// model's columns. A join on a table's name adds nothing that the query's typed columns may read.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be joined to this query",
    label = "expected a table",
    note = "pass a model's query, such as `Post::query()`, a table's name, or `db::sub(..)`"
)]
pub trait JoinSource<M, S> {
    /// The tables of the query after an inner join.
    type Inner;
    /// The tables of the query after a left join.
    type Left;

    #[doc(hidden)]
    fn __into_source(self) -> Source;
}

impl<T: Into<Source>, S> JoinSource<(), S> for T {
    type Inner = S;
    type Left = S;

    fn __into_source(self) -> Source {
        self.into()
    }
}

/// A table that a `right_join` adds to a query.
///
/// A right join keeps every row of the joined table, so a row may lack the query's other tables.
/// After a right join on a model's query, a model query reads every other table as an `Option`,
/// and selects its columns before it runs.
pub trait RightJoinSource<M, S>: JoinSource<M, S> {
    /// The tables of the query after the join.
    type Right;
    /// What the query selects after the join.
    type Selection<Se>;
}

impl<T: Into<Source>, S> RightJoinSource<(), S> for T {
    type Right = S;
    type Selection<Se> = Se;
}

/// The condition of a join, which may read the query's tables and the joined table.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be the condition of this join",
    label = "expected a condition on the query's tables and the joined table",
    note = "compare a column of each table, such as `Post::user_id.eq(User::id)`"
)]
pub trait JoinOn<M, S, I> {
    #[doc(hidden)]
    fn __into_on(self) -> Condition;
}

/// A condition that the join of a `db::table` query takes.
#[doc(hidden)]
pub trait OnCondition {
    fn on(self) -> Condition;
}

impl<C: Into<Condition>> OnCondition for C {
    fn on(self) -> Condition {
        self.into()
    }
}

impl<C: OnCondition, S> JoinOn<(), S, ()> for C {
    fn __into_on(self) -> Condition {
        self.on()
    }
}

/// The columns that [`group_by`](Builder::group_by) accepts.
///
/// A `db::table` query takes a list of names or expressions. A model query takes a column of its
/// tables or a tuple of them, and from then on reads only those columns outside an aggregate.
/// Grouping by a table's key makes every column of that table readable.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't group this query",
    label = "expected columns of the query's tables",
    note = "pass a column such as `Post::user_id`, or a tuple of columns. A model query takes one `group_by`"
)]
pub trait GroupBy<M, S, Mo, I> {
    /// The mode of the query once grouped.
    type Mode;

    #[doc(hidden)]
    fn __into_groups(self) -> Vec<Expr>;
}

impl<G: IntoIterator<Item: IntoColumn>, S, Mo> GroupBy<(), S, Mo, ()> for G {
    type Mode = Mo;

    fn __into_groups(self) -> Vec<Expr> {
        self.into_iter().map(IntoColumn::into_column).collect()
    }
}

/// One column of a model query's `group_by`.
#[doc(hidden)]
pub trait GroupItem<S, I> {
    type Item;

    fn into_group(self) -> Expr;
}

macro_rules! unchecked_groups {
    ($($type:ty),*) => { $(
        impl<S> GroupItem<S, ()> for $type {
            type Item = Opaque;

            fn into_group(self) -> Expr {
                self.into_column()
            }
        }
    )* };
}

unchecked_groups!(&str, String, &String, Expr, Raw);

/// The columns of a model query's `group_by`.
#[doc(hidden)]
pub trait GroupList<S, I> {
    type List;

    fn push(self, groups: &mut Vec<Expr>);
}

impl<S> GroupList<S, ()> for () {
    type List = Nil;

    fn push(self, _groups: &mut Vec<Expr>) {}
}

impl<G: GroupItem<S, I>, S, I> GroupList<S, (I,)> for G {
    type List = Cons<G::Item, Nil>;

    fn push(self, groups: &mut Vec<Expr>) {
        groups.push(self.into_group());
    }
}

impl<G: GroupItem<S, I>, S, I, const N: usize> GroupList<S, [I; 1]> for [G; N] {
    type List = Cons<G::Item, Nil>;

    fn push(self, groups: &mut Vec<Expr>) {
        groups.extend(self.into_iter().map(GroupItem::into_group));
    }
}

impl<G: GroupItem<S, I>, S, I> GroupList<S, Vec<I>> for Vec<G> {
    type List = Cons<G::Item, Nil>;

    fn push(self, groups: &mut Vec<Expr>) {
        groups.extend(self.into_iter().map(GroupItem::into_group));
    }
}

macro_rules! group_lists {
    ($(($item:ident $index:ident $position:tt)),+) => {
        impl<S, $($item: GroupItem<S, $index>, $index),+> GroupList<S, ($($index,)+)> for ($($item,)+) {
            type List = crate::__db_tables![$($item::Item),+];

            fn push(self, groups: &mut Vec<Expr>) {
                $(groups.push(self.$position.into_group());)+
            }
        }
    };
}

group_lists!((A IA 0), (B IB 1));
group_lists!((A IA 0), (B IB 1), (C IC 2));
group_lists!((A IA 0), (B IB 1), (C IC 2), (D ID 3));
group_lists!((A IA 0), (B IB 1), (C IC 2), (D ID 3), (E IE 4));
group_lists!((A IA 0), (B IB 1), (C IC 2), (D ID 3), (E IE 4), (F IF 5));

/// A column that an aggregate of a query reads, such as the one [`max`](Builder::max) takes.
///
/// A `db::table` query takes a name or an expression. A model query takes a column of its model
/// or an expression over its columns, and still takes a name or an untyped expression, which it
/// doesn't check.
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64, pub name: String }
/// # #[model] pub struct Post { pub id: i64, pub votes: i64 }
/// # async fn example() -> laravel::Result<()> {
/// let most: Option<i64> = User::query().max(Post::votes).await?;
/// # Ok(()) }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` isn't a column of this query's model",
    label = "expected a column of the query's model",
    note = "pass a column of the query's model, such as `Post::votes`. To aggregate a joined model's column, select the aggregate, as in `.select(Comment::votes.max())`"
)]
pub trait ColumnIn<M>: IntoColumn {}

impl<C: IntoColumn> ColumnIn<()> for C {}
/// A list of tables that a query of `M` alone reads.
#[doc(hidden)]
pub trait Only<M> {}

impl<M> Only<M> for Nil {}

/// What [`any`](super::any) and [`all`](super::all) combine: untyped conditions into a
/// [`Condition`], and a model's typed conditions into a condition of their own type.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be a condition",
    label = "expected a condition",
    note = "build one with a comparison such as `col(\"votes\").gt(100)`, or wrap SQL in `db::raw!(..)`"
)]
pub trait Combine: IntoCondition {
    /// The combined condition.
    type Combined;

    #[doc(hidden)]
    fn __combined(condition: Condition) -> Self::Combined;
}

macro_rules! untyped_combine {
    ($($untyped:ty),*) => { $(
        impl Combine for $untyped {
            type Combined = Condition;

            fn __combined(condition: Condition) -> Condition {
                condition
            }
        }
    )* };
}

untyped_combine!(Condition, Expr, Raw, Search);

impl<C: Combine> Combine for Option<C> {
    type Combined = C::Combined;

    fn __combined(condition: Condition) -> C::Combined {
        C::__combined(condition)
    }
}

/// A query that [`exists`](super::exists) tests for a row.
///
/// A table query gives an untyped condition. A model query gives a condition on the outer tables
/// that it reads, which are none unless the query is correlated.
pub trait Exists<I> {
    /// The condition that the query returns a row.
    type Condition;

    #[doc(hidden)]
    fn __exists(self) -> Self::Condition;
}

impl<S, Mo, Se> Exists<()> for Builder<(), S, Mo, Se> {
    type Condition = Condition;

    fn __exists(self) -> Condition {
        exists_unchecked(self)
    }
}
