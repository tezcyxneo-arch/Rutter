use crate::ast::*;
use crate::error::{Error, Pos};

pub fn prepare(program: &mut Program) -> Result<(), Error> {
    if program.tests.is_empty() {
        return Err(Error::global("No tests found"));
    }
    if let Some(main) = program.fns.iter_mut().find(|f| f.name == "main") {
        main.name = "__rutter_original_main".into();
    }
    let pos = Pos::new(1, 1);
    let mut body = Vec::new();
    for (name, function, pos) in &program.tests {
        body.push(Stmt::Expr(Expr::Call {
            name: "print".into(),
            args: vec![Expr::Str(format!("test: {}", name), *pos)],
            pos: *pos,
        }));
        body.push(Stmt::Expr(Expr::Call {
            name: function.clone(),
            args: vec![],
            pos: *pos,
        }));
    }
    body.push(Stmt::Expr(Expr::Call {
        name: "print".into(),
        args: vec![Expr::Str(
            format!("{} tests passed", program.tests.len()),
            pos,
        )],
        pos,
    }));
    program.fns.push(FnDecl {
        name: "main".into(),
        type_params: vec![],
        external: None,
        params: vec![],
        ret: None,
        body,
        pos,
    });
    Ok(())
}
