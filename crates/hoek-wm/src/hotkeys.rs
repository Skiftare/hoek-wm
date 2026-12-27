//! Never intercept Windows security shortcuts, even if explicitly misconfigured.
pub fn protected(mods:u32,key:u32)->bool{
    let m=mods & 0x0f; // ALT=1, CTRL=2, SHIFT=4, WIN=8
    (m==8 && key==0x4c) || (m==3 && key==0x2e)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn safety_shortcuts_remain_native(){
        assert!(protected(8,0x4c));assert!(protected(3,0x2e));
        assert!(protected(8|0x4000,0x4c));
        for key in [0x25,0x26,0x27,0x28,0x31,0x39,0x0d]{assert!(!protected(8,key));}
    }
}
