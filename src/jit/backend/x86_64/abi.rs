//! Java 内部调用固定使用 4 个参数寄存器，返回 rax 和 rdx。
//! Rust 边界按宿主 ABI 传参。Win64 在返回地址之后保留 4 个寄存器的栈空间。
use super::*;

#[derive(Clone, Copy)]
pub struct Abi {
    pub regs: &'static [u32],
    home: usize,
}

pub const JAVA: Abi = Abi {
    regs: &[CX, DX, 8, 9],
    home: 0,
};
pub const WIN64: Abi = Abi {
    regs: JAVA.regs,
    home: 4,
};
pub const SYSV: Abi = Abi {
    regs: &[7, 6, DX, CX, 8, 9],
    home: 0,
};

impl Default for Abi {
    fn default() -> Self {
        if cfg!(windows) {
            WIN64
        } else {
            SYSV
        }
    }
}

impl Abi {
    pub fn windows(self) -> bool {
        self.home != 0
    }
    pub fn for_call(self, op: Op) -> Self {
        if op == Op::Indirect {
            self
        } else {
            JAVA
        }
    }
    pub fn slots(self, n: usize) -> usize {
        self.home + n.saturating_sub(self.regs.len())
    }
    pub fn arg(self, i: usize, base: usize) -> Place {
        if i < self.regs.len() {
            Place::Reg(self.regs[i])
        } else {
            Place::Stack(base + self.home + i - self.regs.len())
        }
    }
}

pub fn result(i: usize) -> Place {
    Place::Reg([AX, DX][i])
}

#[cfg(test)]
mod tests {
    use super::*;

    // 在任意 x86-64 宿主执行两种 ABI。第 5 到第 9 个参数检验栈布局，
    // 调用前后的加法确保保存的寄存器和返回值都正确。
    macro_rules! execute_abi {
        ($test:ident, $abi:literal, $layout:expr) => {
            #[test]
            fn $test() {
                type EntryPoint = unsafe extern $abi fn(u64,u64,u64,u64,u64,u64,u64,u64,u64) -> u64;
                extern $abi fn combine(a:u64,b:u64,c:u64,d:u64,e:u64,f:u64,g:u64,h:u64,i:u64) -> u64 {
                    [a,b,c,d,e,f,g,h,i].into_iter().fold(0, |x,y| x*10+y)
                }
                let mut f = Function::new();
                f.params.extend([I64; 9]);
                let entry = f.create_block();
                f.switch_to_block(entry);
                f.append_block_params_for_function_params(entry);
                let args = f.block_params(entry).to_vec();
                let sum = f.iadd(args[0], args[8]);
                let addr = f.iconst(I64, combine as *const () as usize as i64);
                let call = f.indirect(addr, &args, &[I64]);
                let value = f.iadd(f.first_result(call), sum);
                f.return_(&[value]);
                let mut gen = Generator { host: $layout, ..Default::default() };
                let start = gen.function(&f, true).unwrap();
                let end = gen.a.pos();
                gen.frames.append_info(&mut gen.a);
                if $layout.windows() {
                    let [begin,stop,info] = gen.frames.ranges[0];
                    assert_eq!((begin as usize,stop as usize), (start,end));
                    assert!(info as usize >= end && info.is_multiple_of(4));
                    assert_eq!(gen.a.0[info as usize], 1);
                }
                let code = CodeMemory::publish(&gen.a.0, gen.frames.ranges).unwrap();
                // SAFETY: 入口的九个参数和返回值都是 64 位整数，调用约定与生成时相同。
                let fun = unsafe { std::mem::transmute::<usize,EntryPoint>(code.base + start) };
                assert_eq!(unsafe { fun(1,2,3,4,5,6,7,8,9) }, 123456799);
            }
        };
    }
    execute_abi!(windows_shadow_space, "win64", WIN64);
    execute_abi!(system_v_stack_args, "sysv64", SYSV);
}
