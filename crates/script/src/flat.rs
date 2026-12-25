//! The language can also model solid bodies. This stands where the modelling kernel would be, and
//! says that there is none.

use kern_script::kernel::*;
use kern_script::math::{Aabb3, Frame, Point3, Transform, Vec3};

pub struct NoSolids;

/// There is no body, so nothing ever happens to one.
#[derive(Clone, Copy)]
pub enum Never {}

fn none<T>() -> KResult<T> {
    Err(KernelError::unsupported("solid bodies are not built in here")
        .hint("use 2D shapes such as rect, circle and poly"))
}

impl Kernel for NoSolids {
    type Body = Never;

    fn cuboid(&self, _: &Ctx, _: &Frame, _: Vec3) -> KResult<Never> {
        none()
    }
    fn cylinder(&self, _: &Ctx, _: &Frame, _: f64, _: f64) -> KResult<Never> {
        none()
    }
    fn cone(&self, _: &Ctx, _: &Frame, _: f64, _: f64, _: f64) -> KResult<Never> {
        none()
    }
    fn sphere(&self, _: &Ctx, _: &Frame, _: f64) -> KResult<Never> {
        none()
    }
    fn torus(&self, _: &Ctx, _: &Frame, _: f64, _: f64) -> KResult<Never> {
        none()
    }
    fn extrude(&self, _: &Ctx, _: &Profile, _: Vec3) -> KResult<Never> {
        none()
    }
    fn revolve(&self, _: &Ctx, _: &Profile, _: Point3, _: Vec3, _: f64) -> KResult<Never> {
        none()
    }
    fn sweep(&self, _: &Ctx, _: &Profile, _: &Path) -> KResult<Never> {
        none()
    }
    fn loft(&self, _: &Ctx, _: &[Profile], _: bool) -> KResult<Never> {
        none()
    }
    fn boolean(&self, _: &Ctx, _: BoolOp, _: &[&Never], _: &[&Never]) -> KResult<Vec<Never>> {
        none()
    }
    fn section(&self, _: &Ctx, body: &Never, _: &Frame) -> KResult<Vec<Never>> {
        match *body {}
    }
    fn fillet(&self, _: &Ctx, body: &Never, _: &[(usize, f64)]) -> KResult<Never> {
        match *body {}
    }
    fn chamfer(&self, _: &Ctx, body: &Never, _: &[(usize, Chamfer)]) -> KResult<Never> {
        match *body {}
    }
    fn shell(&self, _: &Ctx, body: &Never, _: &[usize], _: f64) -> KResult<Never> {
        match *body {}
    }
    fn offset(&self, _: &Ctx, body: &Never, _: f64) -> KResult<Never> {
        match *body {}
    }
    fn draft(&self, _: &Ctx, body: &Never, _: &[usize], _: &Frame, _: f64) -> KResult<Never> {
        match *body {}
    }
    fn transform(&self, _: &Ctx, body: &Never, _: &Transform, _: &[(u32, u32)]) -> KResult<Never> {
        match *body {}
    }
    fn faces(&self, body: &Never) -> KResult<Vec<FaceInfo>> {
        match *body {}
    }
    fn edges(&self, body: &Never) -> KResult<Vec<EdgeInfo>> {
        match *body {}
    }
    fn mass(&self, body: &Never) -> KResult<Mass> {
        match *body {}
    }
    fn bounds(&self, body: &Never) -> KResult<Aabb3> {
        match *body {}
    }
    fn distance(&self, _: &Ctx, a: &Never, _: &Never) -> KResult<f64> {
        match *a {}
    }
    fn contains(&self, body: &Never, _: Point3) -> KResult<bool> {
        match *body {}
    }
    fn check(&self, body: &Never) -> KResult<Vec<String>> {
        match *body {}
    }
    fn write(&self, _: &Ctx, _: Format, _: &[Part<'_, Never>]) -> KResult<Vec<u8>> {
        none()
    }
    fn read(&self, _: &Ctx, _: &[u8]) -> KResult<Vec<Never>> {
        none()
    }
    fn size(&self, body: &Never) -> usize {
        match *body {}
    }
}
