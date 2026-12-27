//! Stable monitor-local numbering; visiting N materializes 1..=N.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct WorkspaceRange(u8);
impl Default for WorkspaceRange{fn default()->Self{Self(1)}}
impl WorkspaceRange{
    pub fn count(self)->u8{self.0}
    pub fn extend(&mut self,n:u8)->u8 {if (1..=9).contains(&n){self.0=self.0.max(n);} self.0}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn creates_intermediate_numbers_without_shrinking(){
        let mut r=WorkspaceRange::default();
        assert_eq!(r.count(),1);assert_eq!(r.extend(9),9);assert_eq!(r.extend(2),9);
    }
    #[test]fn monitor_ranges_independent_and_invalid_numbers_ignored(){
        let mut a=WorkspaceRange::default();let mut b=WorkspaceRange::default();
        assert_eq!(a.extend(4),4);assert_eq!(b.extend(10),1);assert_eq!(b.extend(0),1);assert_eq!(a.count(),4);
    }
}
