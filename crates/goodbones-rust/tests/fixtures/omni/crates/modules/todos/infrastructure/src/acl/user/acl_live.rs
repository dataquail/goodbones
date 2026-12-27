use todos_domain::ports::acl::user_acl::UserAcl;
use todos_imports::role_access_queries;

pub struct UserAclLive;

impl UserAcl for UserAclLive {
    fn exists(&self, id: u128) -> bool {
        let _ = role_access_queries::NAME;
        id > 0
    }
}
