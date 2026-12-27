//! Pure matching/diagnostic policy for normal RegisterHotKey registrations.
//! Never intercept Windows security shortcuts and never fall back arbitrarily.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Chord{pub mods:u32,pub vk:u32}
impl Chord{
    pub fn pack(self)->usize {((self.mods as usize)<<16)|(self.vk as usize)}
    pub fn label(self)->String{
        let mut parts=Vec::<String>::new();
        for (bit,name) in [(16,"Hoek"),(8,"Win"),(2,"Ctrl"),(1,"Alt"),(4,"Shift")]{if self.mods&bit!=0{parts.push(name.into());}}
        let key=match self.vk{
            0x0d=>"Enter".to_owned(),0x25=>"Left".to_owned(),0x26=>"Up".to_owned(),0x27=>"Right".to_owned(),0x28=>"Down".to_owned(),
            0x20=>"Space".to_owned(),0x30..=0x39|0x41..=0x5a=>char::from_u32(self.vk).unwrap_or('?').to_string(),
            0x70..=0x87=>format!("F{}",self.vk-0x6f),
            n=>format!("VK{n:#x}"),
        };
        parts.push(key);parts.join("+")
    }
}
pub fn protected(mods:u32,key:u32)->bool{
    let m=mods & 0x0f;
    (m==8 && key==0x4c) || (m==3 && key==0x2e)
}
pub fn can_fallback(requested:Chord,fallback:Chord,error:u32,occupied:&[Chord])->bool{
    error==1409 && requested.mods&16==0 && fallback.mods&16==0 && requested!=fallback && !protected(fallback.mods,fallback.vk) && !occupied.contains(&fallback)
}
pub fn diagnostic_bit(action:&str)->usize{
    let bit=match action{
        "terminal"=>0,"focus-left"=>1,"focus-right"=>2,"focus-up"=>3,"focus-down"=>4,"launcher"=>14,
        other=>match other.strip_prefix("workspace-").and_then(|s|s.parse::<usize>().ok()).filter(|&n|(1..=9).contains(&n)){
            Some(n)=>4+n,None=>return 0,
        },
    };
    1usize<<bit
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn safety_shortcuts_remain_native(){
        assert!(protected(8,0x4c));assert!(protected(3,0x2e));assert!(protected(8|0x4000,0x4c));
        for key in [0x25,0x26,0x27,0x28,0x31,0x39,0x0d,0x44]{assert!(!protected(8,key));}
    }
    #[test]fn fallback_only_on_conflict_and_unused_chord(){
        let wanted=Chord{mods:8,vk:0x0d};let fallback=Chord{mods:11,vk:0x0d};
        assert!(can_fallback(wanted,fallback,1409,&[wanted]));
        assert!(!can_fallback(wanted,fallback,5,&[wanted]));
        assert!(!can_fallback(wanted,fallback,1409,&[wanted,fallback]));
        assert!(!can_fallback(wanted,wanted,1409,&[]));
        assert!(!can_fallback(wanted,Chord{mods:8,vk:0x4c},1409,&[]));
        let launcher=Chord{mods:8,vk:0x44};let search_fallback=Chord{mods:11,vk:0x20};
        assert!(can_fallback(launcher,search_fallback,1409,&[launcher]));
        assert!(!can_fallback(launcher,search_fallback,1409,&[launcher,search_fallback]));
    }
    #[test]fn stable_diagnostic_bits_and_effective_encoding(){
        assert_eq!(diagnostic_bit("terminal"),1);
        assert_eq!(diagnostic_bit("focus-down"),1<<4);
        assert_eq!(diagnostic_bit("workspace-1"),1<<5);
        assert_eq!(diagnostic_bit("workspace-9"),1<<13);
        assert_eq!(diagnostic_bit("launcher"),1<<14);
        assert_eq!(diagnostic_bit("workspace-0"),0);
        let c=Chord{mods:11,vk:0x0d};assert_eq!(c.label(),"Win+Ctrl+Alt+Enter");assert_eq!(c.pack(),0x000b000d);
        let logical=Chord{mods:16|4,vk:0x25};assert_eq!(logical.label(),"Hoek+Shift+Left");assert_eq!(logical.pack(),0x00140025);
        assert!(!can_fallback(logical,c,1409,&[]));
    }
}
